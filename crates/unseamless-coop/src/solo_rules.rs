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
//!    reload-but-stay mode, protocol 7, for deaths). 2026-12-07b (live switch `death_restart_runs`,
//!    docs/plans/2026-12-07b/03-death-restart-never-skipped.md, PORT item 122): a death restart is never
//!    skipped, whatever the HP reads (the Chapel holds the world owner at 1 HP): a call from a charted death
//!    site (the host's death kick, the phantom death go-home) or after this player's own death sequence
//!    (boss_rules::own_death_restart) runs, and its warp is not a living player's trip.
//!
//! Each patch is landmark-checked like the other boot patches and fails safe (logged, no-op) on drift.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use eldenring::cs::{CSSessionManager, LobbyState};
use fromsoftware_shared::Subclass;
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::party_place::OwnType;
use windows::Win32::System::LibraryLoader::GetModuleHandleA;
use windows::core::PCSTR;

/// `0x140596450`, the go-home wrapper (19 bytes: `sub rsp,28h; call 0x1405F8E70; test eax,eax; setne al;
/// add rsp,28h; ret`).
const GO_HOME_OFFSET: usize = 0x1_4059_6450 - 0x1_4000_0000;
const GO_HOME_PROLOGUE: [u8; 9] = [0x48, 0x83, 0xEC, 0x28, 0xE8, 0x17, 0x2A, 0x06, 0x00];

static ARMED: AtomicBool = AtomicBool::new(false);
static SKIPPED: AtomicU32 = AtomicU32::new(0);
/// 2026-12-07b (PORT item 122): each charted death site (unseamless_core::death_restart::DEATH_SITE_RVAS, same order)
/// reads as a call of the go-home wrapper inside its function (checked at install, before any hook goes onto those
/// functions, each site on its own; false: that site is not used, the own-death signal still is).
static DEATH_SITES_OK: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
/// A death restart's go-home is running its warp (set around the original call, on the game thread): the warp core's
/// hook does not send it as a living player's trip.
static DEATH_WARP: AtomicBool = AtomicBool::new(false);
/// docs/plans/2026-12-09b/01 (`title_leave`'s map exit line): when this game last asked for a warp (the warp core's
/// hook: trips, the go-home, death restarts, our own travel), `net_watch::mono_ms() + 1` (0 never).
static WARP_REQUEST_MS: AtomicU64 = AtomicU64::new(0);

/// How long ago this game last asked for a warp (None: not this process).
pub(crate) fn last_warp_request() -> Option<std::time::Duration> {
    let at = WARP_REQUEST_MS.load(Ordering::Relaxed).checked_sub(1)?;
    Some(std::time::Duration::from_millis(crate::net_watch::mono_ms().saturating_sub(at)))
}
/// The go-home decision lines written this session, per kind (death restart runs, another go-home runs).
static RESTART_LINES: AtomicU32 = AtomicU32::new(0);
static RUN_LINES: AtomicU32 = AtomicU32::new(0);
/// The last go-home decision (0 none, 1 skipped, 2 ran as a death restart, 3 ran for another reason) and its caller's
/// rva, for boss_rules' "death restart stuck" line.
static LAST_GO_HOME: AtomicU32 = AtomicU32::new(0);
static LAST_GO_HOME_RVA: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Cross review of the merged batch: the load (`world_load::seq() + 1`; 0 none) in which a death restart's go-home last
/// ran. respawn_target sends this player's place as dead only after that (a bare HP-floor mark is not a restart).
static RESTART_RAN_LOAD: AtomicU32 = AtomicU32::new(0);
/// 2026-12-08 (spec 01, PORT item 143): go-homes that ran (not skipped), for boss_rules' death driver.
static GO_HOME_RUNS: AtomicU32 = AtomicU32::new(0);
/// docs/plans/2026-12-07c/05 (leave_watch's arm kinds, log only): the load (`world_load::seq() + 1`; 0 none) a living
/// player's warp (a travel) was last requested in.
static TRAVEL_LOAD: AtomicU32 = AtomicU32::new(0);
/// Same spec: the load (`seq + 1`) the host's "death reset pending" notice (kind 51) was last sent in (once per load).
static NOTICE_LOAD: AtomicU32 = AtomicU32::new(0);
/// The host's death kick (`0x1405A89A0`) and the phantom death go-home (`0x1405A9330`): the functions the charted death
/// sites lie in (unseamless_core::death_restart::DEATH_SITE_FN_RVAS), checked by their entries at install.
const DEATH_KICK_OFFSET: usize = 0x1_405a_89a0 - 0x1_4000_0000;
const DEATH_KICK_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18, 0x57, 0x48, 0x83, 0xEC, 0x40];
const PHANTOM_GO_HOME_OFFSET: usize = 0x1_405a_9330 - 0x1_4000_0000;
const PHANTOM_GO_HOME_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x20];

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
    // Run 35 (owner: getting on Torrent "instantly kicks me off", the host). Static analysis: the ride code
    // has no multiplayer checks; the behaviour script's env 365 (env dispatcher 0x140410DE0, case
    // 0x14041201D) asks 0x1409FA850, true on a host with a guest, and the script dismounts. That one call
    // reads false (xor al,al) for the behaviour scripts; the function's other caller (a menu reason code,
    // 0x140A5FB82) is untouched.
    const RIDE_ENV_SITE: &[pelite::pattern::Atom] = pelite::pattern!("E8 AE 95 26 00 48 8B C8 E8 26 88 5E 00 0F B6 F8");
    live_patch(Live::RideInSession, "behaviour scripts read 'not in multiplayer' (env 365, riding)", RIDE_ENV_SITE, 8, 0xE8, &[0x30, 0xC0, 0x0F, 0x1F, 0x00]);
    // Owner: "I want the loading to be as fast as if there wasnt a multiplayer layer." Static analysis: in
    // a Remote world every map block waits (0x140CB0D50, block-res state 7) for the host's block state
    // (packet 0x43), which the host sends on the guest's 0x35 claim; the guest's claim queue
    // (0x140C97EA0: MOM+0x50, timer +0x2080 lowered by 4 x dt) sends at most 4/s and 1 per frame, so the
    // join's three LOD blocks wait behind the queue (run 35: CurrentLodBlockWait 3.0 s vs 0.6 s solo).
    // The timer's per-claim `addss xmm0,xmm7` -> nop: every queued claim goes out at once (the gate
    // itself stays: blocks still wait for the host's state).
    const CLAIM_THROTTLE_SITE: &[pelite::pattern::Atom] =
        pelite::pattern!("F6 43 04 01 74 1B F3 0F 10 87 80 20 00 00 F3 0F 58 C7");
    live_patch(Live::FastBlockClaims, "a guest's block claims are not throttled (0x140C98057)", CLAIM_THROTTLE_SITE, 14, 0xF3, &[0x0F, 0x1F, 0x40, 0x00]);
    // Run 38 (net_trace): when both games load at once, the guest reads the host's 0x65 "warping" (an
    // allowed type), reloads (protocol 7, WaitReentryToMap), and the host's arrival — 0x0d [02 ..] and 0x1f,
    // sent at the host's TexStabilizeWait — sits unread: the per-member read `0x140CB7820` lets a session
    // outside protocol 6 (or a member still join-waiting) read only the types `0x140CB10D0` allows, from
    // the byte table at `0x140CB110C` (index type - 3; 0 = allowed), and 0x0d / 0x1f are not. The guest's
    // own TexStabilizeWait then waits on the host's character (still "warping" here) until a 15 s timeout
    // (runs 37 and 38: 15.3 / 15.2 s; run 36's sequential trips 0.2-0.4 s). Allow 0x0d and 0x1f there.
    const READ_ALLOWED_SITE: &[pelite::pattern::Atom] = pelite::pattern!("45 32 C0 83 C2 FD 83 FA 75 77 21");
    live_patch(Live::ReentryReadsArrivals, "a reloading game reads another's arrival (0x0d)", READ_ALLOWED_SITE, 0x46, 0x01, &[0x00]);
    live_patch(Live::ReentryReadsArrivals, "a reloading game reads another's arrival (0x1f)", READ_ALLOWED_SITE, 0x58, 0x01, &[0x00]);
    // Run 40-43: the guest's 15 s TexStabilizeWait on trips beside the host's is the host's area-lighting sync
    // (packet 0x52) taken during the guest's load as an in-world change — fixed in join_speed.rs (switch
    // `guest_instant_lighting`). The earlier patch here (`0x14064B5A5`, a client's pending request sent to
    // `0x140648570`, which refuses lobby 6 and drops it) was the wrong target and is gone.
    //
    // Fades (switch `short_fades`): the map exit's fade-out and its sound fade, and the fade-in after a load,
    // are 0.5 s each (the shared constant [0x1432A3BE0] at five loads, an immediate at 0x140AFC5E3); the exit
    // states 5/6 wait for both. The loads are pointed at a 0.1 constant of .rdata (0x1429FB2C0, a float
    // table) and the immediate set to 0.1; the shared 0.5 itself is untouched.
    const FADE_OUT_A: &[pelite::pattern::Atom] = pelite::pattern!("F3 0F 10 05 AB 76 7A 02 F3 0F 11 45 9F");
    const FADE_OUT_B: &[pelite::pattern::Atom] = pelite::pattern!("F3 0F 10 05 FB 71 7A 02 F3 0F 11 45 9F");
    const FADE_OUT_IMM: &[pelite::pattern::Atom] = pelite::pattern!("89 75 97 C7 45 9F 00 00 00 3F 48 8B 0D");
    const SOUND_FADE_A: &[pelite::pattern::Atom] = pelite::pattern!("F3 0F 10 15 FB 74 7A 02 0F 57 C9 E8 E3");
    const SOUND_FADE_B: &[pelite::pattern::Atom] = pelite::pattern!("F3 0F 10 0D B1 74 7A 02 E8 8C E3 2A 00");
    const FADE_IN: &[pelite::pattern::Atom] = pelite::pattern!("F3 0F 10 05 AC A1 7A 02 F3 0F 11 45 B7");
    live_patch(Live::ShortFades, "the map exit's fade-out 0.1 s (0x140AFC52D)", FADE_OUT_A, 4, 0xAB, &[0x8B, 0xED, 0xEF, 0x01]);
    live_patch(Live::ShortFades, "the map exit's fade-out 0.1 s (0x140AFC9DD)", FADE_OUT_B, 4, 0xFB, &[0xDB, 0xE8, 0xEF, 0x01]);
    live_patch(Live::ShortFades, "the map exit's fade-out 0.1 s (0x140AFC5E3)", FADE_OUT_IMM, 6, 0x00, &[0xCD, 0xCC, 0xCC, 0x3D]);
    live_patch(Live::ShortFades, "the map exit's sound fade 0.1 s (0x140AFC6DD)", SOUND_FADE_A, 4, 0xFB, &[0xDB, 0xEB, 0xEF, 0x01]);
    live_patch(Live::ShortFades, "the map exit's sound fade 0.1 s (0x140AFC727)", SOUND_FADE_B, 4, 0xB1, &[0x91, 0xEB, 0xEF, 0x01]);
    live_patch(Live::ShortFades, "the fade-in after a load 0.1 s (0x140AF9A2C)", FADE_IN, 4, 0xAC, &[0x8C, 0x18, 0xF0, 0x01]);
    // The old map's release (switch `quick_old_map_release`, off): Cleanup (0x140AF6F67) and MoveMap_Finish
    // (0x140AED8B1) wait until CSDelayDeleteStep ([0x144590748], a 10+1-slot ring shifting a slot a frame) is
    // empty: ~10 frames. The `je` -> `jmp`: the load goes on while the old map is still being deleted (a higher
    // memory peak; the ring itself is unchanged, so nothing is freed early).
    const CLEANUP_DRAIN: &[pelite::pattern::Atom] = pelite::pattern!("48 8B 05 E5 97 A9 03 83 78 40 00 74 0A");
    const MOVEMAP_FINISH_DRAIN: &[pelite::pattern::Atom] = pelite::pattern!("48 8B 05 9B 2E AA 03 83 78 40 00 74 0A");
    live_patch(Live::QuickOldMapRelease, "Cleanup does not wait for the old map's deletes (0x140AF6F67)", CLEANUP_DRAIN, 11, 0x74, &[0xEB]);
    live_patch(Live::QuickOldMapRelease, "MoveMap_Finish does not wait for the old map's deletes (0x140AED8B1)", MOVEMAP_FINISH_DRAIN, 11, 0x74, &[0xEB]);
    // Owner's rule 4 (2026-12-02): "Dying as a guest should drop their runes in the host world, the host shouldnt be
    // able to see the guest runes, but the guest should have to run back and pick up their runes like normal single
    // player session. If they leave while their runes are dropped, in their solo world, they can pickup the runes at the
    // same spot." Static analysis (docs/PORT-2.7.2.0.md item 61): the guest death step 0x1405A9330 drops runes
    // (0x1405961D0 -> bloodstain builder 0x1405FD3C0, local only: nothing is sent) for chr type 0 / 8 or a co-op table
    // type whose mask passes; a white phantom (1) fails the table test at 0x1405A9379 first. The builder places the
    // stain at the home record (GameMan+0xB00, where the guest was in its own world) unless this is its own world
    // (0x1405FD44B), and every load's InGameStart (0x140595320) hides a stain for any type but 0 (0x14059537B). So:
    // the guest's `je` goes to the drop; the stain goes where it died; a load keeps it for types 0 and 1. The death
    // screen's "runes lost" line follows (0x1405A44CC). BloodstainData is block + position only, so the same stain is
    // there at home.
    const RUNE_DROP_TYPE: &[pelite::pattern::Atom] = pelite::pattern!("84 C0 74 22 48 8B CF E8 0D 9D FE FF 0F B6 C0 83 F8 1F");
    const RUNE_DROP_SCREEN: &[pelite::pattern::Atom] = pelite::pattern!("84 C0 74 D4 48 8B CB E8 BA EB FE FF");
    const RUNE_DROP_PLACE: &[pelite::pattern::Atom] = pelite::pattern!("E8 47 DE 07 00 84 C0 75 22 BE 01 00 00 00");
    const RUNE_DROP_KEEP: &[pelite::pattern::Atom] = pelite::pattern!("E8 15 A2 CC FF 83 38 00 74 52 48 8B 0D");
    live_patch(Live::GuestRuneDrop, "a guest's death drops its runes (0x1405A9379)", RUNE_DROP_TYPE, 3, 0x22, &[0x1A]);
    live_patch(Live::GuestRuneDrop, "a guest's death screen shows the runes lost (0x1405A44CC)", RUNE_DROP_SCREEN, 3, 0xD4, &[0x1A]);
    live_patch(Live::GuestRuneDrop, "the lost runes lie where the player died (0x1405FD44B)", RUNE_DROP_PLACE, 7, 0x75, &[0xEB]);
    // One patch for both bytes: a second patch would look for the landmark the first one changed (run 48: the jbe
    // was never written, leaving `cmp 1; je`).
    live_patch(Live::GuestRuneDrop, "a load keeps a phantom's lost runes (cmp 1; jbe, 0x14059537D)", RUNE_DROP_KEEP, 7, 0x00, &[0x01, 0x76]);
    // 3. The go-home wrapper.
    let base = match unsafe { GetModuleHandleA(PCSTR::null()) } {
        Ok(h) => h.0 as usize,
        Err(e) => {
            log::error!("solo_rules: GetModuleHandle(NULL) failed: {e}; go-home hook not installed");
            return;
        }
    };
    IMAGE_BASE.store(base, Ordering::Relaxed);
    // 2026-12-07b (review of spec 03): the death sites' functions are read before any hook goes in (boss_rules hooks the
    // phantom death go-home's entry as its "death step (guest)"; read after it, the check failed on every run).
    check_death_sites(base);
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
    install_wander_ghost(base);
    install_speffect_log(base);
    install_retn("send all phantoms home", base + SEND_HOME_OFFSET, &SEND_HOME_PROLOGUE, gate_send_home);
    install_retn("co-op client count", base + COOP_COUNT_OFFSET, &COOP_COUNT_PROLOGUE, gate_coop_count);
    install_retn("character type condition", base + CHR_TYPE_TEST_OFFSET, &CHR_TYPE_TEST_PROLOGUE, gate_chr_type);
    // Diagnostics: which world event asks which condition, and what it reads (logged on change).
    install_retn("condition log: client type count", base + CLIENT_COUNT_TEST_OFFSET, &CLIENT_COUNT_TEST_PROLOGUE, log_client_count);
    install_retn("condition log: is my world", base + MY_WORLD_TEST_OFFSET, &MY_WORLD_TEST_PROLOGUE, log_my_world);
    install_retn("condition log: is my world (immediate)", base + MY_WORLD_NOW_OFFSET, &MY_WORLD_NOW_PROLOGUE, log_my_world_now);
    install_retn("condition log: map owner", base + MAP_OWNER_TEST_OFFSET, &MAP_OWNER_TEST_PROLOGUE, log_map_owner);
    // Build 21 (live switch `melina_watch`, log only): event 950's distance and counter tests. Off in the switch file at
    // start: not installed (build 20's code path; turning the switch on later then logs no verdicts until a restart).
    // Spec 2026-12-28/04: the distance test hook also carries the party's place rule (`party_place`,
    // `boss_start_any_player`), and spec 2026-12-09/07 `npc_sign_anywhere` (installed unless all of them are off in the
    // switch file at start).
    if melina_watch_off_at_start() {
        log::info!("solo_rules: event 950's distance and counter test hooks not installed (live switch melina_watch is off in the switch file at start)");
        if party_place_off_at_start() && npc_sign_anywhere_off_at_start() {
            log::info!("solo_rules: the distance test hook not installed (party_place, boss_start_any_player and npc_sign_anywhere are off in the switch file at start too)");
        } else {
            install_retn("condition log: story rest distance", base + STORY_DISTANCE_TEST_OFFSET, &STORY_DISTANCE_TEST_PROLOGUE, log_story_distance);
        }
    } else {
        install_retn("condition log: story rest distance", base + STORY_DISTANCE_TEST_OFFSET, &STORY_DISTANCE_TEST_PROLOGUE, log_story_distance);
        install_retn("condition log: story rest counter", base + STORY_VALUE_TEST_OFFSET, &STORY_VALUE_TEST_PROLOGUE, log_story_value);
    }
    // Spec 2026-12-28/07 (PORT item 192; built first for spec 2026-12-09b/11, PORT item 180).
    log::info!("solo_rules: guest_rest_story {} (a guest's rest events 950 and 3041 are its own: their world test, their scene, its skip and its end; a client load starts 950 and its counters from common event 0, the other inits skipped)", if live(Live::GuestRestStory) { "on" } else { "off" });
    // Spec 2026-12-09b/12: `spirit_create_any_block` built (PORT item 181; reserved in build 26, PORT item 160).
    log::info!("solo_rules: spirit_create_any_block {} (each own spirit create record also goes to the members as kind 78; a 0x4E the reader refuses, or no create within 1 s of a record, is created here from the record)", if live(Live::SpiritCreateAnyBlock) { "on" } else { "off" });
    // Spec 2026-12-09b/13: `melina_anim_mirror` built (PORT item 182; reserved in build 26, PORT item 167).
    log::info!("solo_rules: melina_anim_mirror {} (the game that has Melina sends each change of her animation while she stands, kind 75, at most 4 a second; the mirror plays her talk set (20000-20099, 30000-30099) through the game's own event animation request, ids more than 1 s late dropped)", if live(Live::MelinaAnimMirror) { "on" } else { "off" });
    // Spec 2026-12-09b/14 (PORT item 183).
    log::info!("solo_rules: melina_face_here {} (a mirrored Melina keeps the sender's spot and faces this game's player; under 0.6 m: the game's own pick)", if live(Live::MelinaFaceHere) { "on" } else { "off" });
    // Spec 2026-12-09b/15: `spectate_swap_highlight` built (PORT item 184; reserved in build 26, PORT item 169).
    log::info!("solo_rules: spectate_swap_highlight {} (while spectating, a watched slot whose item changed gets select byte 1 in its swapped slot formatter call once: the game's own flash; every other swapped call of the four slots gets 0; a flash that does not read back 1 -> the slot shows empty for 6 frames)", if live(Live::SpectateSwapHighlight) { "on" } else { "off" });
    // Spec 2026-12-09b/16 (PORT item 185).
    log::info!("solo_rules: spectate_pouch {} (the watched game sends its pouch, kind 76; while spectating, the HUD's pouch panel opens with the watched player's hold and shows its four pouch items; the own pouch button opens nothing then)", if live(Live::SpectatePouch) { "on" } else { "off" });
    log::info!(
        "solo_rules: send_budget {}, reset_fast_tick {}, recv_pool_large {} (the chunks a partner may have in flight and the pools of a session, set when it is made; the short network tick for a world reset)",
        if live(Live::SendBudget) { "on" } else { "off" },
        if live(Live::ResetFastTick) { "on" } else { "off" },
        if live(Live::RecvPoolLarge) { "on" } else { "off" }
    );
    log::info!(
        "solo_rules: kept_guest_prompts {}, role_reward_veto {} (the game's going-home button lock lasts only while this game really leaves; a guest does not get the helper's own reward)",
        if live(Live::KeptGuestPrompts) { "on" } else { "off" },
        if live(Live::RoleRewardVeto) { "on" } else { "off" }
    );
    log::info!("solo_rules: temp_flags_follow_map {} (a guest's temporary map flags end when their map is left and come from the host when it loads)", if live(Live::TempFlagsFollowMap) { "on" } else { "off" });
    log::info!(
        "solo_rules: party_place {}, guest_own_type {}, networked_flags_now {} (what a script does to the world when the player walks somewhere happens for any member; a guest wakes enemies as itself; the scripts' networked map flags go to the other games at the change)",
        if live(Live::PartyPlace) { "on" } else { "off" },
        if live(Live::GuestOwnType) { "on" } else { "off" },
        if live(Live::NetworkedFlagsNow) { "on" } else { "off" }
    );
    log::info!(
        "solo_rules: scripted_loss_host_dies {}, held_host_alive {} (the Chapel is lost when nobody stands in its fight; a boss's next step does not stop for a host who lies dead while a guest fights on)",
        if live(Live::ScriptedLossHostDies) { "on" } else { "off" },
        if live(Live::HeldHostAlive) { "on" } else { "off" }
    );
    log::info!(
        "solo_rules: fight_entered_step {}, fight_copy_mark {} (a guest inside a started boss fight is marked as in it, by its own game and on the copies)",
        if live(Live::FightEnteredStep) { "on" } else { "off" },
        if live(Live::FightCopyMark) { "on" } else { "off" }
    );
    install_retn("this game's own session id", base + LOCAL_ID_OFFSET, &LOCAL_ID_PROLOGUE, gate_local_id);
    install_retn("rest respawn wait", base + REST_WAIT_STEP_OFFSET, &REST_WAIT_STEP_PROLOGUE, gate_rest_wait);
    install_retn("warp core (a guest stays in the session)", base + WARP_CORE_OFFSET, &WARP_CORE_PROLOGUE, gate_warp_core);
    crate::travel::install(base);
    crate::talk_sync::install(base);
    // Spec 2026-12-08/04: before cutscene_watch (the 0x68 send's bytes are read before its log hook goes on).
    crate::boss_intro::install(base);
    crate::cutscene_watch::install(base);
    crate::net_watch::install(base);
    crate::send_budget::install(base);
    crate::boss_rules::install(base);
    crate::spectate_hud::install(base);
    crate::spectate_items::install(base);
    crate::revive_players::install(base);
    crate::grace_watch::install(base);
    crate::partner_motion::install(base);
    crate::join_speed::install(base);
    crate::horse_watch::install(base);
    crate::scene_drain::install(base);
    crate::net_trace::install(base);
    crate::combat_watch::install(base, !combat_watch_off_at_start());
    // One parry verdict (docs/plans/2026-12-08/05-one-parry-verdict.md): the parry test and the apply point, only with
    // `parry_claims` on in the switch file at start.
    crate::parry_sole::install(base, !parry_claims_off_at_start());
    // Crit co-op's hit gate (PORT item 157): the damage apply's load of the victim's action-modifier word; the frame tick
    // decides whether it opens anything (crit co-op on and `crit_every_enemy` on).
    crate::features::crit_coop::install(base);
    // The 0x04 sender's timer check (docs/plans/2026-12-07/03-fast-enemy-sync.md): hooked only with `fast_enemy_sync` on
    // in the switch file at start.
    crate::enemy_sync::install(base, !fast_enemy_sync_off_at_start() && live(Live::FastEnemySync));
    crate::boss_clear::install(base);
    crate::leave_lock::install(base);
    crate::temp_life::install(base);
    crate::fight_mark::install(base);
    crate::instant_join::install(base);
    crate::instant_leave::install(base);
    crate::leave_watch::install(base);
    crate::spirit_share::install(base);
    crate::features::summons::install(base);
    crate::pseudo_multi::install(base);
    crate::ending::install(base);
    crate::items_both::install(base);
    crate::quest_watch::install(base);
    crate::grace_map::install(base);
    crate::session_items::install(base);
    crate::flag_sync::install(base);
    // The game's own banners for the other players (docs/plans/2026-12-08/09-the-games-own-banners.md): the observe
    // hook on the banner request, the called functions byte-checked.
    crate::game_banner::install(base);
    crate::coop_messages::install(base);
    // The region hook only with `door_watch` on in the switch file at start (docs/plans/2026-12-06/01-boss-fog-prompts.md):
    // off, the game's own region test runs untouched (no hook on 0x140A67800).
    crate::door_watch::install(base, !door_watch_off_at_start() && live(Live::DoorWatch));
    // Log-only probes of the white walls and the door prompt (docs/plans/2026-12-05/02-wall-and-door-probes.md).
    crate::draw_watch::install(base);
    crate::objact_watch::install(base);
    crate::wall_watch::install(base);
    // Log-only probe of the NPC summon signs (docs/plans/2026-12-06/09-summon-signs-probe.md): hooked only with
    // `sign_watch` on in the switch file at start.
    crate::sign_watch::install(
        base,
        !sign_watch_off_at_start() && live(Live::SignWatch),
        !guest_npc_signs_off_at_start() && live(Live::GuestNpcSigns),
    );
    crate::solo_feel::install(base);
    // docs/plans/2026-12-28/04 (PORT item 189): the two region tests (any member's body counts where a script asks for the
    // player's place), hooked unless `party_place` and `boss_start_any_player` are both off in the switch file at start.
    crate::party_view::install(base, !party_place_off_at_start());
    // docs/plans/2026-12-28/15 (PORT item 198): where a condition keeps its instruction's index (no hook).
    crate::hand_waits::install(base);
    // docs/plans/2026-12-28/14 (PORT item 200): the guest's team, random waits, the twig, lost runes in an arena.
    crate::guest_body::install(base);
    // docs/plans/2026-12-07c/04-boss-targets-probe.md: the boss target read and the game's clear and replan, byte-checked
    // (no hook; boss_watch only calls them from its frame tick).
    crate::boss_watch::install(base);
    // The item dialog's landmarks (docs/plans/2026-12-07c/06-one-reward-popup-at-a-time.md; no hook).
    crate::item_popup::install(base);
    // Melina's placement beside the sender (docs/plans/2026-12-07c/07-melina-on-both-screens.md).
    crate::melina_mirror::install(base);
    MODULES_INSTALLED.store(true, Ordering::Relaxed);
    install_retn("talk question log", base + TALK_ENV_OFFSET, &TALK_ENV_PROLOGUE, log_talk_env);
    install_retn("grace usable for a guest", base + GRACE_CHECK_OFFSET, &GRACE_CHECK_PROLOGUE, gate_grace_check);
    install_retn("grace log: usable", base + GRACE_QUERY_OFFSET, &GRACE_QUERY_PROLOGUE, log_grace_usable);
    install_retn("grace log: level", base + GRACE_LEVEL_OFFSET, &GRACE_QUERY_PROLOGUE, log_grace_level);
    let site = base + GO_HOME_OFFSET;
    if !code_reads(site, &GO_HOME_PROLOGUE) {
        let seen = crate::patch::code_view(site, GO_HOME_PROLOGUE.len());
        log::warn!("solo_rules: go-home wrapper at {site:#x} reads {seen:02x?}, expected {GO_HOME_PROLOGUE:02x?}; not hooked");
        return;
    }
    // SAFETY: a byte-verified function entry; the callback forwards to the original unless it skips.
    let hook = unsafe { crate::hook::place_retn("solo_rules: GO_HOME_OFFSET", site, gate_go_home, CallbackOption::None, HookFlags::empty()) };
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
/// Run 39 (owner: "NPC's like Ranni at church of Elleh and merchants like Kale still had the ghost npc look
/// like they were a visiter"). Static: past the two explicit looks (`[chr+0x540]`, `[[chr+0x190]+0xB8]+0x44`)
/// the choice is `0x140D4BC80(row, index)`: the character's param row (`0x1403F1440(chr, &out)`: NpcParam
/// `[chr+0x20C]`, or `[chr+0x54C]`) holds four look ids (+0x4, +0x4C, +0x50, +0x54) and the index comes from
/// the character's network state (vtable +0x168 -> `0x14025FB90` / `0x14025FB70`), so a map NPC on a
/// session member's game can get another look than in single player. Live switch `npc_solo_look` (build 22: log
/// only): it gave a chr type 0 character its row look at index 0, but map NPCs are chr type 5, so it never fired;
/// the guest's ghosts were chr type 4, made at creation (the wander-ghost test, [`gate_wander_ghost`]). The rewrite
/// is gone; the switch now adds the NpcParam row's wander-ghost fields to [`log_npc_look`]'s line.
const CHR_ROW_OFFSET: usize = 0x1_403f_1440 - 0x1_4000_0000;
const CHR_ROW_PROLOGUE: [u8; 17] = [0x48, 0x89, 0x5C, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x30, 0xF6, 0x81, 0x39, 0x05, 0x00, 0x00, 0x20];
const ROW_LOOK_OFFSET: usize = 0x1_40d4_bc80 - 0x1_4000_0000;
const ROW_LOOK_HEAD: [u8; 7] = [0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x05];
const ROW_LOOK_TAIL: [u8; 12] = [0x48, 0x33, 0xC4, 0x48, 0x89, 0x44, 0x24, 0x10, 0x4C, 0x8B, 0x41, 0x08];

/// EMEVD 2009[11] SendAllPhantomsHome -> Lua event 4113 -> ReportHostLeaveArea `0x14059F290` (world risk register,
/// static): on the host it sets member entry +0xEE = 1 on every member, and +0xEE is read only by the cutscene send
/// `0x140CA39A0`, which then skips that member — nothing clears it again but member setup. So after one such story
/// event the host's cutscenes (packet 0x68) never reach the guest again, and a guest event waiting for one hangs.
/// The go-home it queues is already skipped (`gate_go_home`). After the handler runs, the marks are cleared.
const SEND_HOME_OFFSET: usize = 0x1_4059_f290 - 0x1_4000_0000;
const SEND_HOME_PROLOGUE: [u8; 11] = [0x48, 0x8B, 0xC4, 0x57, 0x48, 0x81, 0xEC, 0xD0, 0x00, 0x00, 0x00];

fn gate_send_home(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers; the trampoline of the (handler, event, args) Lua handler.
    let r = unsafe { &*regs };
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    let ret = ori_fn(r.rcx, r.rdx, r.r8, r.r9);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !any_session() {
            return;
        }
        let base = IMAGE_BASE.load(Ordering::Relaxed);
        let sm = peek::<usize>(base + (0x1_43d8_1560 - 0x1_4000_0000));
        let (first, end) = (peek::<usize>(sm + 0x78), peek::<usize>(sm + 0x80));
        if first < 0x10000 || end < first || end - first > 0x100 * 8 {
            return;
        }
        let mut cleared = 0;
        for m in (first..end).step_by(0x100) {
            if peek::<u8>(m + 0xee) != 0 {
                // SAFETY: the member entry's own cutscene-skip byte, on the game thread, right after the game set it.
                unsafe { ((m + 0xee) as *mut u8).write_volatile(0) };
                cleared += 1;
            }
        }
        log::info!(
            "solo_rules: an event sent all phantoms home (ReportHostLeaveArea) — the go-home is skipped; {cleared} member(s)' cutscene-skip mark cleared so cutscenes still reach them"
        );
    }));
    ret as usize
}

/// Characters whose look was logged: (NpcParam, event entity) -> the look last logged.
static LOOKS_SEEN: std::sync::Mutex<Option<std::collections::HashMap<(i32, u32), i32>>> = std::sync::Mutex::new(None);

/// A non-player character's look in a session and every input of the choice, once per (NpcParam `[chr+0x60]`,
/// entity `[chr+0x1E8]`) and again when its look changes (up to 400). Run 40-46 keyed this on `[chr+0x20C]`, which
/// is the role-param override (-1 on almost everyone), so only one line was ever written. The look's runtime input
/// is the effects module `[[chr+0x190]+0xB8]` +0x44: each frame `0x140488910` resets it to -2 and an active
/// SpEffect whose SpEffectVfxParam row has phantomParamOverwriteType 2 writes its PhantomParam id there
/// (`0x140488DBC`). The active SpEffects (`[chr+0x178]`, list head +8; entry id +8, next +0x30) are listed, so a
/// host/guest diff by entity names the SpEffect that gives an NPC its ghost look on the guest only.
fn log_npc_look(base: usize, chr: usize, look: i32, code_ok: bool) {
    let npc = peek::<i32>(chr + 0x60);
    let entity = peek::<u32>(chr + 0x1e8);
    let Ok(mut g) = LOOKS_SEEN.try_lock() else { return };
    let seen = g.get_or_insert_with(Default::default);
    if seen.get(&(npc, entity)) == Some(&look) || (seen.len() >= 400 && !seen.contains_key(&(npc, entity))) {
        return;
    }
    seen.insert((npc, entity), look);
    let row_looks = if code_ok {
        let mut out = [0u64; 2];
        // SAFETY: `code_ok` ([`CHR_ROW_PROLOGUE`], [`ROW_LOOK_HEAD`] and [`ROW_LOOK_TAIL`] byte-checked in
        // [`npc_look_log`]); the shapes of the look choice's own calls (`0x1403F0D29`, `0x1403F0D34`): the row of a
        // live ChrIns into a 16-byte out struct, then its look at an index.
        unsafe {
            let row = std::mem::transmute::<usize, extern "win64" fn(usize, *mut [u64; 2]) -> usize>(base + CHR_ROW_OFFSET)(chr, &mut out);
            let f = std::mem::transmute::<usize, extern "win64" fn(usize, u32) -> i32>(base + ROW_LOOK_OFFSET);
            format!("{} {} {} {}", f(row, 0), f(row, 1), f(row, 2), f(row, 3))
        }
    } else {
        "?".to_string()
    };
    // Live switch `npc_solo_look` (log only): the NpcParam row's wander-ghost fields (docs/plans/2026-12-06/
    // 08-npc-ghost-look.md).
    let wander = if live(Live::NpcSoloLook) {
        match wander_fields(base, chr) {
            Some((id, change, model)) => format!("; wander ghost {id} change {} ghost model {model}", u8::from(change)),
            None => "; wander ghost ? change ? ghost model ?".to_string(),
        }
    } else {
        String::new()
    };
    let mut effects = Vec::new();
    let list = peek::<usize>(chr + 0x178);
    let mut entry = peek::<usize>(list + 8);
    while entry >= 0x10000 && effects.len() < 32 {
        effects.push(peek::<i32>(entry + 8).to_string());
        entry = peek::<usize>(entry + 0x30);
    }
    log::info!(
        "solo_rules: look of a non-player character in a session — NpcParam {npc}, entity {entity}, chr type {}, team {}, look {look}; +0x540 {}, effects-module look {}, role override +0x20C {}, row looks (index 0-3) {row_looks}; SpEffects [{}]; alpha {:.2} {:.2} {:.2} {:.2}, fade {:#x}{wander}",
        peek::<i32>(chr + 0x68),
        peek::<u8>(chr + 0x6c),
        peek::<i32>(chr + 0x540),
        peek::<i32>(peek::<usize>(peek::<usize>(chr + 0x190) + 0xb8) + 0x44),
        peek::<i32>(chr + 0x20c),
        effects.join(" "),
        peek::<f32>(chr + 0x238),
        peek::<f32>(chr + 0x240),
        peek::<f32>(chr + 0x248),
        peek::<f32>(chr + 0x24c),
        peek::<u8>(chr + 0x1c0)
    );
}

/// The event / talk-script SpEffect apply `0x1405E2E80(&entity id, SpEffect id)` (EMEVD 2004:8 via `0x140569866`,
/// returns to `0x1405698C2`; talk scripts at `0x140EAAFE4`, return `0x140EAAFE9`): logged in a session (log only),
/// so the SpEffect a guest's own NPC event applies shows with its caller.
const SET_SPEFFECT_OFFSET: usize = 0x1_405e_2e80 - 0x1_4000_0000;
const SET_SPEFFECT_HEAD: [u8; 20] = [
    0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x30, 0x8B, 0xFA, 0xC6, 0x44, 0x24, 0x50, 0x00, 0x48, 0x8B, 0xD9,
];
static SPEFFECT_LOGS: AtomicU32 = AtomicU32::new(0);
/// Build 21's silent cap of the event SpEffect log (all lines), kept for `stamina_watch` off.
const SPEFFECT_LOGS_OLD_CAP: u32 = 600;

fn install_speffect_log(base: usize) {
    let site = base + SET_SPEFFECT_OFFSET;
    if !code_reads(site, &SET_SPEFFECT_HEAD) {
        log::warn!("solo_rules: the event SpEffect apply at {site:#x} does not read as expected; not logged");
        return;
    }
    // SAFETY: a byte-checked function entry whose stolen bytes (17 to the call at +0x14) hold no relative
    // instruction; the callback reads the arguments and logs, and returns the moved original.
    let hook = unsafe {
        crate::hook::place_jmp(
            "solo_rules: SET_SPEFFECT_OFFSET",
            site,
            move |regs: *mut Registers, ori: usize| -> usize {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    let r = &*regs;
                    // stamina_watch (spec 05): per (effect, entity) with count lines and a cap line, not a silent cap.
                    let watch = live_stamina_watch();
                    if watch && !crate::stamina_watch::effect_log_open() {
                        return;
                    }
                    if !any_session() || (!watch && SPEFFECT_LOGS.fetch_add(1, Ordering::Relaxed) >= SPEFFECT_LOGS_OLD_CAP) {
                        return;
                    }
                    let base = IMAGE_BASE.load(Ordering::Relaxed);
                    let caller = peek::<usize>(r.rsp as usize).wrapping_sub(base);
                    let source = match caller {
                        0x5_698c2 => "an event script",
                        0xea_afe9 => "a talk script",
                        _ => "other",
                    };
                    let (id, entity) = (r.rdx as i32, peek::<u32>(r.rcx as usize));
                    if watch {
                        crate::stamina_watch::log_effect_apply(id, entity, source, caller);
                        return;
                    }
                    log::info!("solo_rules: SpEffect {id} applied to entity {entity} by {source} (caller rva {caller:#x})");
                }));
                ori
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("solo_rules: event SpEffect apply logged at {site:#x}");
        }
        Err(e) => log::warn!("solo_rules: SpEffect log hook failed: {e:?}"),
    }
}

/// The look line of a non-player character in a session ([`log_npc_look`]). Build 22: log only. Its rewrite (an
/// ordinary map character of chr type 0 got its row look at index 0, live switch `npc_solo_look`) never fired: map
/// NPCs are chr type 5 (docs/plans/2026-12-06/08-npc-ghost-look.md).
fn npc_look_log(base: usize, chr: usize, look: i32) {
    if peek::<usize>(chr) == base + PLAYER_INS_VTABLE_OFFSET {
        return;
    }
    let code_ok = code_reads(base + CHR_ROW_OFFSET, &CHR_ROW_PROLOGUE)
        && code_reads(base + ROW_LOOK_OFFSET, &ROW_LOOK_HEAD)
        && code_reads(base + ROW_LOOK_OFFSET + 11, &ROW_LOOK_TAIL);
    log_npc_look(base, chr, look, code_ok);
}

static IMAGE_BASE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static STATE_OVERRIDES: AtomicU32 = AtomicU32::new(0);

/// Install a `Retn` hook at a byte-verified entry; logs the outcome.
fn install_retn(name: &str, site: usize, prologue: &[u8], body: fn(*mut Registers, usize) -> usize) {
    if !code_reads(site, prologue) {
        let seen = crate::patch::code_view(site, prologue.len());
        log::warn!("solo_rules: {name} at {site:#x} reads {seen:02x?}, expected {prologue:02x?}; not hooked");
        return;
    }
    // SAFETY: a byte-verified function entry; the body forwards to the original.
    match unsafe { crate::hook::place_retn(name, site, body, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("solo_rules: {name} hooked at {site:#x}");
        }
        Err(e) => log::error!("solo_rules: hooking {name} failed: {e:?}"),
    }
}

/// Whether `event`'s script only draws (live switch `guest_world_drawing`): a guest that asks "am I the host" there is told yes.
fn host_only_drawing(event: usize) -> bool {
    let Some((id, _)) = event_of(event) else { return false };
    let yes = live(Live::GuestWorldDrawing) && crate::solo_feel::drawing_event(id, event);
    if yes {
        crate::hand_waits::host_only_drawing(id);
    }
    yes
}

fn gate_multiplay_state(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers; rcx = the EcTestMultiplayState object (forwarded by value).
    let r = unsafe { &*regs };
    let this = r.rcx as usize;
    // SAFETY: `ori` is the trampoline of a one-argument (rcx) function whose result lands in [rcx+0x18].
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    let ret = ori_fn(r.rcx, r.rdx, r.r8, r.r9);
    // Spec 2026-12-07b/04 item 1 (`hook_timing`): this hook's own part, timed until it returns.
    let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::MultiplayState);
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
        // 2026-12-03 (rig run: a fog wall at the opened door on the guest, gone when it left): with 4 left vanilla
        // the guest read neither "multiplayer" nor "single player", so scripts such as 90005881/90005883 took
        // their multiplayer branch. The guest now reads 4 true like the host; 5/6 (invasion) read false on both.
        let solo = match (host, state) {
            (true, 2 | 3) => false,
            (false, 2 | 3) if live(Live::GuestPlayersSolo) => false,
            (true, 4) => true,
            (false, 4) if live(Live::GuestSoloState) => true,
            (_, 5 | 6) if live(Live::GuestSoloState) => false,
            (false, 1) => false,
            // Spec 2026-12-28/15 decision 4: a script that only draws may take the guest for the host. The one that asks
            // (10003738) keeps a visitor out of the dark room the host walks into, with a wall on the visitor's game alone.
            (false, 0) if host_only_drawing(r.r8 as usize) => true,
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
            // Build 19 never dumped the scripts that ask only this (live switch `script_watch`).
            if live(Live::ScriptWatch) {
                dump_world_script(r.r8 as usize);
            }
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
    // Spec 2026-12-07b/04 item 1 (`hook_timing`): this hook's own part, timed until it returns.
    let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::OtherCondition);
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
///     no co-op phantoms (the guest is not "a white phantom" to its own world either). Except the scripts that count a
///     phantom like the host: [`guest_own_type`].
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

/// The test's comparison of a count.
fn compare_count(count: f32, op: u32, target: f32) -> bool {
    match op {
        0 => count == target,
        1 => count != target,
        2 => count > target,
        3 => count < target,
        4 => count >= target,
        5 => count <= target,
        _ => false,
    }
}

/// Spec 2026-12-28/04 decision 5 (`guest_own_type`, pure): a guest's answer to a script that asks for its own character
/// type; None: `no_coop_phantoms` decides. A script that counts the host and a phantom alike (an enemy's wake-up, an
/// ambush) gets the game's own answer: it wants this player whatever its type. A lever for the world's owner alone sees one.
fn own_type_answer(own: OwnType, chr_type: i8, op: u32, target: f32, vanilla: bool) -> Option<bool> {
    match own {
        OwnType::Own => Some(vanilla),
        OwnType::Owner if chr_type == 0 => Some(compare_count(1.0, op, target)),
        // A visitor's own half (OwnType::Helper) is `guest_fog_follow`'s, asked before this.
        _ => None,
    }
}

/// The scripts whose own-type line was written (once per event id).
static OWN_TYPE_SAID: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());
const OWN_TYPE_LINES_MAX: usize = 200;

/// The own-type rule for one test of the player on a guest.
fn guest_own_type(event: usize, entity: u32, chr_type: i8, op: u32, target: f32, vanilla: bool) -> Option<bool> {
    if entity != unseamless_core::party_place::LOCAL_PLAYER || !(chr_type == 0 || coop_chr_type(chr_type)) || !live(Live::GuestOwnType) {
        return None;
    }
    let (id, _) = event_of(event)?;
    if !crate::party_view::guest_here() {
        return None;
    }
    let own = crate::party_view::own_type(id, event);
    let answer = own_type_answer(own, chr_type, op, target, vanilla)?;
    if let Ok(mut said) = OWN_TYPE_SAID.try_lock()
        && said.len() < OWN_TYPE_LINES_MAX
        && !said.contains(&id)
    {
        said.push(id);
        match own {
            OwnType::Owner => log::info!("solo_rules: own type 0 answered for event {id} (a lever or door that asks for the world's owner)"),
            _ => log::info!("solo_rules: own type kept for event {id} (asks types 0 and 1)"),
        }
    }
    Some(answer)
}

fn gate_chr_type(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    // Spec 2026-12-07b/04 item 1 (`hook_timing`): this hook's own part, timed until it returns.
    let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::CharType);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let this = r.rcx as usize;
        if this < 0x10000 {
            return;
        }
        let chr_type = peek::<i8>(this + 0x2c);
        let (entity, op, target) = (peek::<u32>(this + 0x28), peek::<u32>(this + 0x30), peek::<f32>(this + 0x34));
        let vanilla = peek::<u8>(this + 0x18) & 1;
        let mut verdict = vanilla;
        // Spec 2026-12-28/06 (`fight_entered_step`, `fight_copy_mark`): the boss fog gates of this load, from the visitor's
        // fogs' own question (on the host too).
        if entity == unseamless_core::fog_rules::LOCAL_PLAYER && chr_type == unseamless_core::fog_rules::COOP_PHANTOM_TYPE {
            crate::solo_feel::coop_fog_asked(r.r8 as usize);
        }
        // Spec 2026-12-07c/02 decision 3 and spec 2026-12-28/12 (`guest_fog_follow`): the visitor's own half of a boss fog on a
        // guest sees this player as a co-op phantom (a count of 1) before no_coop_phantoms is asked.
        if crate::solo_feel::guest_fog_follow(r.r8 as usize, entity, chr_type, vanilla) {
            verdict = u8::from(compare_count(1.0, op, target));
            let flags = (this + 0x18) as *mut u8;
            // SAFETY: the live condition object the game just evaluated (its flags byte).
            unsafe { flags.write_volatile((flags.read_volatile() & 0xFE) | verdict) };
        } else if let Some(own) = guest_own_type(r.r8 as usize, entity, chr_type, op, target, vanilla != 0) {
            verdict = u8::from(own);
            if verdict != vanilla {
                let flags = (this + 0x18) as *mut u8;
                // SAFETY: the live condition object the game just evaluated (its flags byte).
                unsafe { flags.write_volatile((flags.read_volatile() & 0xFE) | verdict) };
            }
        } else if coop_chr_type(chr_type) && live(Live::NoCoopPhantoms) && in_session() {
            verdict = compare_count(0.0, op, target) as u8;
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
        // Build 19 never dumped 9005811 / 9005813, which ask this (live switch `script_watch`).
        if live(Live::ScriptWatch) {
            dump_world_script(r.r8 as usize);
        }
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
const GRACE_QUERY_OFFSET: usize = 0x1_401c_9bc0 - 0x1_4000_0000;
const GRACE_LEVEL_OFFSET: usize = 0x1_401c_9ac0 - 0x1_4000_0000;
const GRACE_QUERY_PROLOGUE: [u8; 9] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xD9];
const CONDITION_LOG_MAX: u32 = 8000;
/// Talk-question lines' session cap. Build 23 counted them in [`CONDITION_LOG_MAX`] as well; with `log_budgets` they are
/// counted apart from it ([`talk_apart`]), so they cannot use up the world conditions' log.
const TALK_LOG_MAX: u32 = 1500;
static TALK_LOGS: AtomicU32 = AtomicU32::new(0);
/// The session cap line's name: [`TALK_LOG_MAX`] is counted through `door_watch::take_line`, so the session's last talk
/// line is followed by one cap line (the per-load cap line promises more at the next load, which this one overrides).
const TALK_CAP_NAME: &str = "solo_rules: talk questions (whole session)";
/// docs/plans/2026-12-07c/11-logs-that-last-and-fewer-hitches.md decision 1 (live switch `log_budgets`): build 23's
/// [`TALK_LOG_MAX`] ran out at H 02:00:53 and G1 02:01:09, before Melina at the Margit grace, Gostoc and Godrick. The
/// talk lines are budgeted per load ([`TALK_LOAD_LINES`]) and per talk script (ESD id and block, [`TALK_SCRIPT_LINES`]
/// a load), and the [`TALK_WINDOW`] after any talk command 128 has its own [`TALK_WINDOW_LINES`] (Melina's and the grace
/// talk's questions); the session total is only a safety cap ([`TALK_SAFETY_MAX`]).
/// docs/plans/2026-12-08/14-smaller-logs-and-missing-probes.md decision 1 (same switch): 100 a load and 100 a talk window
/// (build 24: 400 and 300; the talk questions were 657 KB of build 24's host log).
const TALK_LOAD_LINES: u32 = unseamless_core::log_budget::TALK_LOAD_LINES;
const TALK_SCRIPT_LINES: u32 = 60;
const TALK_WINDOW_LINES: u32 = unseamless_core::log_budget::TALK_WINDOW_LINES;
const TALK_WINDOW: std::time::Duration = std::time::Duration::from_secs(30);
const TALK_SAFETY_MAX: u32 = 6000;

/// The session cap of the talk lines: build 23's [`TALK_LOG_MAX`], or with `log_budgets` the safety cap.
fn talk_log_max() -> u32 {
    if live(Live::LogBudgets) { TALK_SAFETY_MAX } else { TALK_LOG_MAX }
}

/// The talk window a talk line falls in (pure): the number of the last talk command 128 when it ran [`TALK_WINDOW`] or
/// less ago, else None.
fn talk_window(spawn: Option<(u32, std::time::Duration)>) -> Option<u32> {
    spawn.filter(|(_, age)| *age <= TALK_WINDOW).map(|(n, _)| n)
}

/// A talk environment's script (`CSEzStateTalkEnv`, PORT item 119's static study: +0x08 its TalkScript, +0x10 the talk
/// ESD id; the TalkScript holds the ESD id again at +0x20 and its map block at +0x58, the reads talk_sync's relay uses):
/// (ESD id, map block). The env's own fields are read as the hook's other env reads are; the TalkScript behind +0x08 is
/// followed only when it is an aligned user-space address that lies in memory the OS reported readable in the last second
/// (`door_watch::readable_cached`: never an OS question inside the game's talk code, talk_sync's rule; review of spec
/// 2026-12-07c/11: build 23 never followed this pointer here). The block is None unless all that holds and the
/// TalkScript's own ESD id is the environment's (a check that +0x08 is that script).
fn talk_script_id(env: usize) -> (i32, Option<u32>) {
    let esd = peek::<i32>(env + 0x10);
    let script = peek::<usize>(env + 0x08);
    let block = (talk_script_plausible(script) && crate::door_watch::readable_cached(script, TALK_SCRIPT_READ)
        && peek::<i32>(script + 0x20) == esd)
        .then(|| peek::<u32>(script + 0x58));
    (esd, block)
}

/// The TalkScript bytes [`talk_script_id`] reads: up to its block at +0x58.
const TALK_SCRIPT_READ: usize = 0x5C;

/// Whether a TalkScript pointer is an aligned user-space address (pure).
fn talk_script_plausible(script: usize) -> bool {
    (0x10000..0x0000_7FFF_FFFF_0000).contains(&script) && script.is_multiple_of(8)
}

/// How a talk line names its script (pure): `ESD {id} block {block}` (`block ?` when unknown).
fn talk_id_text(esd: i32, block: Option<u32>) -> String {
    match block {
        Some(b) => format!("ESD {esd} block {b:#x}"),
        None => format!("ESD {esd} block ?"),
    }
}

/// The per-script cap line's key text (pure): `{esd}/{block}`.
fn talk_scope_text(esd: i32, block: Option<u32>) -> String {
    match block {
        Some(b) => format!("{esd}/{b:#x}"),
        None => format!("{esd}/?"),
    }
}
static CONDITION_LOGS: AtomicU32 = AtomicU32::new(0);
/// Review of spec 2026-12-07c/11 (`log_budgets`): the talk lines written apart from [`CONDITION_LOGS`] (their own
/// numbering, `condition #t{n}`), and whether the world-condition log's one cap line was written.
static TALK_WRITTEN: AtomicU32 = AtomicU32::new(0);
static CONDITION_CAP_SAID: AtomicBool = AtomicBool::new(false);

/// Whether a condition line of `kind` is counted apart from [`CONDITION_LOG_MAX`] (pure): the talk questions with
/// `log_budgets`. Build 23 counted every talk line in both caps; with the talk total raised to [`TALK_SAFETY_MAX`] the
/// talk lines would have filled the 8000-line condition log, and both kinds would then have stopped with no cap line.
fn talk_apart(kind: &str, budgets: bool) -> bool {
    budgets && kind == "talk question"
}

/// Whether a condition line still has room in [`CONDITION_LOG_MAX`] (pure): a line counted apart always has.
fn condition_room(written: u32, apart: bool) -> bool {
    apart || written < CONDITION_LOG_MAX
}

/// Whether the condition log is full for a line of `kind`. With `log_budgets` the first line that finds it full writes
/// one cap line (build 23 stopped silently).
fn condition_log_full(kind: &str) -> bool {
    let budgets = live(Live::LogBudgets);
    if condition_room(CONDITION_LOGS.load(Ordering::Relaxed), talk_apart(kind, budgets)) {
        return false;
    }
    if budgets && !CONDITION_CAP_SAID.swap(true, Ordering::Relaxed) {
        log::info!(
            "solo_rules: world conditions: line cap reached ({CONDITION_LOG_MAX} lines); no more condition lines this session (talk questions have their own cap of {TALK_SAFETY_MAX})"
        );
    }
    true
}
/// Last verdict per (kind, event and operands, the asking event's map block): the block is 0 with live switch
/// `script_watch` off (build 19's keys) or when the asker is not a script event.
static CONDITION_SEEN: std::sync::Mutex<Option<std::collections::HashMap<ConditionKey, u64>>> = std::sync::Mutex::new(None);
/// (kind, event and operands, map block).
type ConditionKey = (&'static str, u64, u32);

/// A world condition's log key (pure). Build 19 keyed a condition by (kind, event, slot, operands) alone, so the m18
/// copies of a shared common script (the same event id and slot in another map block) were never logged: with
/// `block` (the asking event's map block, `+0x7C`) each block's copy gets its own line (live switch `script_watch`).
fn condition_key(kind: &'static str, id: u32, slot: u16, operands: u64, block: Option<u32>) -> ConditionKey {
    (kind, (u64::from(id) << 32) ^ (u64::from(slot) << 16) ^ operands, block.unwrap_or(0))
}

/// The asking event's map block (`CSEmkEventIns+0x7C`, the field `log_map_owner` reads), when `event` is one.
fn event_block(event: usize) -> Option<u32> {
    event_of(event).map(|_| peek::<u32>(event + 0x7c))
}

/// Talk lines per load (live switch `script_watch`): build 19 used the whole [`TALK_LOG_MAX`] by 18:56:28 (host) and
/// 18:56:27 (guest), most of it one grace script's env 15 at about 120 lines a second, so nothing of the Stranded
/// Graveyard's talk was logged. Now a (script, question, answer) is written only the first time it is seen in a load,
/// at most [`TALK_LOAD_MAX`] lines a load, with one line when that cap is reached.
const TALK_LOAD_MAX: u32 = 300;

#[derive(Default)]
struct TalkBudget {
    load: u32,
    seen: std::collections::HashSet<(u64, u32, i32)>,
    lines: u32,
    cap_said: bool,
    /// `log_budgets`: lines per talk script (ESD id, block) in this load, and the scripts whose cap line was written.
    scripts: std::collections::HashMap<(i32, u32), u32>,
    script_caps: std::collections::HashSet<(i32, u32)>,
    /// `log_budgets`: the talk window (the number of its talk command 128), its lines and whether its cap line was written.
    window: Option<u32>,
    window_lines: u32,
    window_cap_said: bool,
}

/// What one talk line does under `log_budgets` (pure, [`TalkBudget::admit_scoped`]).
#[derive(Debug, PartialEq, Eq)]
enum ScopedAdmit {
    /// Write the line.
    Log,
    /// Write the load's one cap line.
    LoadCap,
    /// Write this script's one cap line of the load.
    ScriptCap,
    /// Write the talk window's one cap line.
    WindowCap,
    /// Write nothing.
    Skip,
}

#[derive(Debug, PartialEq, Eq)]
enum TalkAdmit {
    /// Write the line.
    Log,
    /// Write the one cap line of this load.
    Cap,
    /// Write nothing.
    Skip,
}

impl TalkBudget {
    /// Whether `(script, env, answer)` is written in load `load` (pure).
    fn admit(&mut self, load: u32, key: (u64, u32, i32)) -> TalkAdmit {
        self.start_load(load);
        if self.seen.contains(&key) {
            return TalkAdmit::Skip;
        }
        if self.lines >= TALK_LOAD_MAX {
            if self.cap_said {
                return TalkAdmit::Skip;
            }
            self.cap_said = true;
            return TalkAdmit::Cap;
        }
        self.seen.insert(key);
        self.lines += 1;
        TalkAdmit::Log
    }

    /// A new load starts the load's budgets over (the talk window is its own: it may span a load).
    fn start_load(&mut self, load: u32) {
        if load != self.load {
            self.load = load;
            self.seen.clear();
            self.lines = 0;
            self.cap_said = false;
            self.scripts.clear();
            self.script_caps.clear();
        }
    }

    /// `log_budgets` (spec 2026-12-07c/11 decision 1): whether `(script, env, answer)` of talk script `talk` (ESD id,
    /// block) is written in load `load` (pure). Once per key and load as before. Inside a talk window (`window`: the
    /// number of the talk command 128 that opened it) only the window's own [`TALK_WINDOW_LINES`] count; outside it the
    /// load's [`TALK_LOAD_LINES`] and the script's [`TALK_SCRIPT_LINES`] a load. Each cap writes one line.
    fn admit_scoped(&mut self, load: u32, key: (u64, u32, i32), talk: (i32, u32), window: Option<u32>) -> ScopedAdmit {
        self.start_load(load);
        if self.seen.contains(&key) {
            return ScopedAdmit::Skip;
        }
        if let Some(w) = window {
            if self.window != Some(w) {
                self.window = Some(w);
                self.window_lines = 0;
                self.window_cap_said = false;
            }
            if self.window_lines >= TALK_WINDOW_LINES {
                if self.window_cap_said {
                    return ScopedAdmit::Skip;
                }
                self.window_cap_said = true;
                return ScopedAdmit::WindowCap;
            }
            self.seen.insert(key);
            self.window_lines += 1;
            return ScopedAdmit::Log;
        }
        if self.lines >= TALK_LOAD_LINES {
            if self.cap_said {
                return ScopedAdmit::Skip;
            }
            self.cap_said = true;
            return ScopedAdmit::LoadCap;
        }
        let n = self.scripts.get(&talk).copied().unwrap_or(0);
        if n >= TALK_SCRIPT_LINES {
            return if self.script_caps.insert(talk) { ScopedAdmit::ScriptCap } else { ScopedAdmit::Skip };
        }
        // A load's script map stays small; past 4096 scripts a new one is not counted apart (the load's cap still holds).
        if self.scripts.len() < 4096 || self.scripts.contains_key(&talk) {
            self.scripts.insert(talk, n + 1);
        }
        self.seen.insert(key);
        self.lines += 1;
        ScopedAdmit::Log
    }
}

static TALK_BUDGET: std::sync::Mutex<Option<TalkBudget>> = std::sync::Mutex::new(None);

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
    if condition_log_full(kind) {
        return;
    }
    let ev = event_of(event);
    let (id, slot) = ev.unwrap_or((0, 0));
    let block = if live(Live::ScriptWatch) { event_block(event) } else { None };
    let key = condition_key(kind, id, slot, operands, block);
    let Ok(mut seen) = CONDITION_SEEN.try_lock() else {
        return;
    };
    let map = seen.get_or_insert_with(Default::default);
    if map.insert(key, verdict) == Some(verdict) {
        return;
    }
    drop(seen);
    if kind != "talk question" && live(Live::LogBudgets) && !condition_budget(key, any_session()) {
        return;
    }
    if kind == "talk question" && !crate::door_watch::take_line(&TALK_LOGS, talk_log_max(), TALK_CAP_NAME) {
        return;
    }
    let script_watch = live(Live::ScriptWatch);
    write_condition(kind, event, ev, verdict, || {
        let what = what();
        match (script_watch, block) {
            (true, Some(block)) => format!("{what}; block {block:#x} L{}", crate::world_load::seq()),
            (true, None) => format!("{what}; L{}", crate::world_load::seq()),
            (false, _) => what,
        }
    });
}

/// One condition line (counted in [`CONDITION_LOG_MAX`]; a talk line with `log_budgets` apart, numbered `t{n}`). Under
/// live switch `script_watch` the asking event's map block and this game's load number go inside the parentheses, so the
/// line's shape stays build 19's.
fn write_condition(kind: &str, event: usize, ev: Option<(u32, u16)>, verdict: u64, what: impl FnOnce() -> String) {
    let n = if talk_apart(kind, live(Live::LogBudgets)) {
        format!("t{}", TALK_WRITTEN.fetch_add(1, Ordering::Relaxed) + 1)
    } else {
        (CONDITION_LOGS.fetch_add(1, Ordering::Relaxed) + 1).to_string()
    };
    let lobby = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
    let asker = match ev {
        Some((id, slot)) => format!("event {id} slot {slot}"),
        None => format!("caller object {event:#x}"),
    };
    log::info!("solo_rules: condition #{n} [{lobby:?}] {kind} ({}) from {asker} -> {verdict}", what());
}

/// docs/plans/2026-12-08/14-smaller-logs-and-missing-probes.md decision 1 (`log_budgets`): outside a session (the game's
/// own solo scripts) a world condition writes at most
/// [`CONDITION_KEY_LINES`](unseamless_core::log_budget::CONDITION_KEY_LINES) lines a load per key (a flapping verdict),
/// and at most [`CONDITION_SOLO_LINES`](unseamless_core::log_budget::CONDITION_SOLO_LINES) a load in all. Each cap writes
/// one line a load. In a session every change is written, as in build 24 ([`condition_steps`]). (outside-a-session
/// lines, per key.)
struct ConditionBudget {
    solo: unseamless_core::log_budget::Lines,
    keys: unseamless_core::log_budget::PerKey<ConditionKey>,
}
static CONDITION_BUDGET: std::sync::Mutex<Option<ConditionBudget>> = std::sync::Mutex::new(None);

/// Whether a changed condition's line is written (game thread; a busy budget skips the line, never waits).
fn condition_budget(key: ConditionKey, in_session: bool) -> bool {
    use unseamless_core::log_budget::{Admit, CONDITION_KEY_LINES, CONDITION_SOLO_LINES, Per, cap_line};
    // Review of spec 2026-12-08/14: in a session no budget applies, so a busy lock never drops a proof line either.
    if in_session {
        return true;
    }
    let load = u64::from(crate::world_load::seq());
    let (solo, keyed) = {
        let Ok(mut g) = CONDITION_BUDGET.try_lock() else { return false };
        let b = g.get_or_insert_with(|| ConditionBudget { solo: Default::default(), keys: Default::default() });
        condition_steps(b, key, in_session, load)
    };
    match (solo, keyed) {
        (Admit::Cap, _) => {
            log::info!("{}", cap_line("world-condition lines outside a session", CONDITION_SOLO_LINES, Per::Load));
            false
        }
        (_, Admit::Cap) => {
            log::info!("{} (each condition's later changes this load are not written)", cap_line("lines of one world condition outside a session", CONDITION_KEY_LINES, Per::Load));
            false
        }
        (Admit::Write, Admit::Write) => true,
        _ => false,
    }
}

/// The two budgets' steps for one changed condition (pure): outside a session the load's solo budget first; then the
/// key's own lines. In a session neither applies (review of spec 2026-12-08/14: the world-condition proofs of 07c/02 and
/// 12-08/04, the 9005800 / 9005801 fog verdicts and a door's own-world answer, are a key's change at the moment of the
/// walk or press, often its third or later change of a load; build 24's in-session lines capped this way would have
/// saved about 4 KB a session). Build 24's session cap [`CONDITION_LOG_MAX`] still holds.
fn condition_steps(
    b: &mut ConditionBudget,
    key: ConditionKey,
    in_session: bool,
    load: u64,
) -> (unseamless_core::log_budget::Admit, unseamless_core::log_budget::Admit) {
    use unseamless_core::log_budget::{Admit, CONDITION_KEY_LINES, CONDITION_SOLO_LINES};
    if in_session {
        return (Admit::Write, Admit::Write);
    }
    let solo = b.solo.admit(load, CONDITION_SOLO_LINES);
    if solo != Admit::Write {
        return (solo, Admit::Skip);
    }
    (solo, b.keys.admit(load, key, CONDITION_KEY_LINES))
}

/// A talk question's line under live switch `script_watch` ([`TalkBudget`]): once per (script, question, answer) and
/// load, outside the condition change map, inside [`TALK_LOG_MAX`] and [`CONDITION_LOG_MAX`] (with `log_budgets` inside
/// [`TALK_SAFETY_MAX`] only, [`talk_apart`]). `talk`: the script's ESD id and block with `log_budgets` on (the scoped
/// budgets, [`log_talk_scoped`]), None for build 23's budget.
fn log_talk_line(script: usize, id: u32, value: i32, kind: u32, talk: Option<(i32, Option<u32>)>) {
    let max = talk_log_max();
    if condition_log_full("talk question") || !crate::door_watch::cap_open(&TALK_LOGS, max) {
        return;
    }
    let load = crate::world_load::seq();
    if let Some((esd, block)) = talk {
        log_talk_scoped(script, id, value, kind, (esd, block), load, max);
        return;
    }
    let admit = {
        let Ok(mut budget) = TALK_BUDGET.try_lock() else { return };
        budget.get_or_insert_with(TalkBudget::default).admit(load, (script as u64, id, value))
    };
    match admit {
        TalkAdmit::Skip => {}
        TalkAdmit::Cap => {
            log::info!("solo_rules: talk questions: {TALK_LOAD_MAX} lines in load L{load}; no more talk lines until the next load");
        }
        TalkAdmit::Log => {
            if !crate::door_watch::take_line(&TALK_LOGS, TALK_LOG_MAX, TALK_CAP_NAME) {
                return;
            }
            write_condition("talk question", 0, None, u64::from(value as u32), || {
                format!("script {script:#x} env {id} answer {value} (type {kind}); L{load}")
            });
        }
    }
}

/// [`log_talk_line`] with `log_budgets` (spec 2026-12-07c/11 decision 1): the scoped budgets and the script's ESD id and
/// block in the line; each cap line names its scope.
fn log_talk_scoped(script: usize, id: u32, value: i32, kind: u32, (esd, block): (i32, Option<u32>), load: u32, max: u32) {
    let window = talk_window(crate::talk_sync::last_spawn_age());
    let admit = {
        let Ok(mut budget) = TALK_BUDGET.try_lock() else { return };
        budget.get_or_insert_with(TalkBudget::default).admit_scoped(load, (script as u64, id, value), (esd, block.unwrap_or(0)), window)
    };
    match admit {
        ScopedAdmit::Skip => {}
        ScopedAdmit::LoadCap => log::info!(
            "solo_rules: talk questions: {TALK_LOAD_LINES} lines in load L{load}; no more talk lines until the next load (a talk command 128's 30 s window has its own {TALK_WINDOW_LINES})"
        ),
        ScopedAdmit::ScriptCap => log::info!(
            "solo_rules: talk question cap for {} reached this load ({TALK_SCRIPT_LINES})",
            talk_scope_text(esd, block)
        ),
        ScopedAdmit::WindowCap => log::info!(
            "solo_rules: talk questions: the 30 s Melina window's cap reached ({TALK_WINDOW_LINES} lines, talk command 128 #{})",
            window.unwrap_or(0)
        ),
        ScopedAdmit::Log => {
            if !crate::door_watch::take_line(&TALK_LOGS, max, TALK_CAP_NAME) {
                return;
            }
            let in_window = if window.is_some() { " (talk command 128 window)" } else { "" };
            write_condition("talk question", 0, None, u64::from(value as u32), || {
                format!("script {script:#x} {} env {id} answer {value} (type {kind}); L{load}{in_window}", talk_id_text(esd, block))
            });
        }
    }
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
    // Spec 2026-12-07b/04 item 1 (`hook_timing`): this hook's own part, timed until it returns.
    let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::OtherCondition);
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

/// Test 3 (white walls): every script that asks "is this my world" has its instructions logged once per id, on both
/// games (door_watch's dump, capped), so the next run shows what each one draws or changes.
fn dump_world_script(event: usize) {
    if in_session()
        && let Some((id, _)) = event_of(event)
    {
        crate::door_watch::dump_event(id, event);
    }
}

fn log_my_world(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    // Spec 2026-12-07b/04 item 1 (`hook_timing`): this hook's own part, timed until it returns.
    let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::OtherCondition);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let this = r.rcx as usize;
        if this >= 0x10000 {
            let operand = peek::<u8>(this + 0x28);
            // A script on the own-world list (door / fog) gets the single-player answer on a guest.
            // Spec 2026-12-28/07 decisions 1 and 2 (`guest_rest_story`): a guest's rest scene is its own.
            if let Some((id, _)) = event_of(r.r8 as usize)
                && (crate::solo_feel::own_world_event(id, r.r8 as usize)
                    || crate::solo_feel::boss_fog_own_world(id, r.r8 as usize, false)
                    || own_scene_answers(id, r.r8 as usize))
            {
                let flags = (this + 0x18) as *mut u8;
                // SAFETY: the live condition object the game just evaluated (its flags byte).
                unsafe { flags.write_volatile((flags.read_volatile() & 0xFE) | u8::from(operand == 0)) };
            } else if operand == 0
                && let Some((id, _)) = event_of(r.r8 as usize)
                && let Some(mine) = crate::hand_waits::condition(id, r.r8 as usize, this)
            {
                // Spec 2026-12-28/15 (`guest_hand_waits`): the wait belongs to whoever hits or gestures.
                let flags = (this + 0x18) as *mut u8;
                // SAFETY: as above.
                unsafe { flags.write_volatile((flags.read_volatile() & 0xFE) | u8::from(mine)) };
            }
            let verdict = u64::from(peek::<u8>(this + 0x18) & 1);
            log_condition("is my world", r.r8 as usize, u64::from(operand), verdict, || format!("operand {operand}"));
            story_my_world(r.r8 as usize, verdict != 0);
            dump_world_script(r.r8 as usize);
        }
    }));
    ret as usize
}

/// Whether the immediate world test `event` stands on ends it (1003[14]).
fn ends_event(event: usize) -> bool {
    crate::draw_watch::script_args(event, 1).is_some_and(|(bank, index, _)| (bank, index) == (1003, 14))
}

fn log_my_world_now(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let mut ret = call_original(r, ori);
    // Spec 2026-12-07b/04 item 1 (`hook_timing`): this hook's own part, timed until it returns.
    let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::OtherCondition);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let operand = r.rdx as u8;
        // A script on the own-world list (door / fog) gets the single-player answer on a guest: world type 0.
        // Spec 2026-12-07c/02 decision 2 (`intro_keeps_world`): a hand interaction's test whose branch plays a cutscene
        // keeps its true answer.
        // Spec 2026-12-28/12 decision 5: never at an end that wants the opposite ("end if this IS my world": the visitor's fog
        // 2051452841 would end on the guest it is for).
        // Spec 2026-12-28/15 (`guest_hand_waits`): the tests around a wait for this player's own hit or gesture.
        if let Some((id, _)) = event_of(r.rcx as usize)
            && ((crate::solo_feel::own_world_event(id, r.rcx as usize)
                && !(operand == 0 && ends_event(r.rcx as usize))
                && !crate::solo_feel::keeps_true_answer(id, r.rcx as usize))
                || crate::solo_feel::boss_fog_own_world(id, r.rcx as usize, true)
                || own_scene_answers(id, r.rcx as usize)
                || crate::hand_waits::now(id, r.rcx as usize))
        {
            ret = (ret & !0xff) | u64::from(operand == 0);
        }
        // Spec 2026-12-08/04 decision 4 (`intro_by_walker`): on the host, a guest walker's boss start answers "another
        // world" at the test that guards its intro's warp (2002[11]/[12]): the host takes the no-warp scene, nobody is
        // pulled in.
        if let Some((id, _)) = event_of(r.rcx as usize)
            && crate::boss_intro::another_world(r.rcx as usize, id)
        {
            ret = (ret & !0xff) | u64::from(operand == 1);
        }
        // Spec 2026-12-28/07 decision 3 (`guest_rest_story`): common event 0's own-world guard on a client load.
        if let Some((id, _)) = event_of(r.rcx as usize)
            && id == unseamless_core::melina::COMMON_EVENT
            && story_client_load(r.rcx as usize, operand, ret & 0xff == 1)
        {
            ret = (ret & !0xff) | u64::from(operand == 0);
        }
        // Nothing above answered, and the test is about to end a guest's copy.
        if ret & 0xff == 1
            && operand == 1
            && let Some((id, slot)) = event_of(r.rcx as usize)
        {
            let block = peek::<u32>(r.rcx as usize + 0x7c);
            if crate::guest_alone::reward_test(id, r.rcx as usize) {
                // Spec 2026-12-28/11 decision 1 (`guest_script_rewards`): it guards the reward of a deed.
                ret &= !0xff;
            } else {
                // Spec 2026-12-28/03 decision 5 (`temp_flags_follow_map`): "the player is in this map".
                crate::temp_life::own_world_end(id, r.rcx as usize, block);
                crate::guest_alone::host_only_ended(id, slot, r.rcx as usize, block);
            }
        }
        log_condition("is my world (now)", r.rcx as usize, u64::from(operand), ret & 0xff, || format!("operand {operand}"));
        dump_world_script(r.rcx as usize);
    }));
    ret as usize
}

/// Build 21 (docs/plans/2026-12-05b/05-melina-torrent-probes.md, live switch `melina_watch`, log only): the story
/// events whose rest test is logged at every restart, with every verdict, once per restart generation and again when
/// a verdict changes. Event 950 (Melina's first meeting; its dump in build 20's logs, both games): it ends at once with
/// flag 951 on; else it waits up to 3 s for "my world" (group 10) AND flag 9000 (resting) AND the player (10000) within
/// 2 m of one of eight graces (groups 1-8) AND (the counter 955 (3 bits) == 2 OR >= 3 OR grace 2 OR grace 6), and
/// ends if that failed when the 3 s ran out.
const STORY_REST_WATCH: [u32; 1] = [950];
/// Event 950's eight graces: the target entity of its 3[3] distance tests, groups 1 to 8 in order (build 20's dump).
const STORY_REST_GRACES: [u32; 8] =
    [1_042_361_950, 1_043_371_950, 1_046_381_950, 1_041_381_950, 1_044_351_950, 1_042_371_950, 1_044_341_950, 1_043_351_950];
/// The graces (indices into [`STORY_REST_GRACES`], groups 2 and 6) that need no counter.
const STORY_REST_NO_COUNTER: [usize; 2] = [1, 5];
/// The "resting" flag event 950 tests (3[0], group 11), read when its "my world" test runs.
const STORY_REST_FLAG: u32 = 9000;
/// The counter event 950 tests (3[12], groups 12 and 13: flags 955.. as a 3-bit value, == 2 and >= 3).
const STORY_REST_COUNTER: u32 = 955;
const STORY_REST_LOG_MAX: u32 = 100;
static STORY_REST_LOGS: AtomicU32 = AtomicU32::new(0);
/// World resets seen on this game (its own and followed ones): with the load number, a restart generation.
static STORY_RESETS: AtomicU32 = AtomicU32::new(0);
/// A watched event's test after this long without one starts a new restart inside its generation: a restart by a world
/// reset this mod did not run (a solo rest; the host's own rest before a guest joined). While the event waits (up to
/// 3 s) its tests run every frame; after it ends or passes, none run until something restarts it.
const STORY_RESTART_GAP: std::time::Duration = std::time::Duration::from_secs(1);
/// `CS::EcTestDistance`'s test (`0x14057B770`, vtable `0x142A60D20` slot 1; static, read-only): +0x2C entity A, +0x30
/// entity B, +0x34 radius (f32), +0x29 inside (1) or outside (0); verdict bit 0 of +0x18. Like every condition test it
/// is called by the group evaluator `0x1405835D0` with r8 = the asking event (the same register the "is my world" log
/// reads); the test itself does not read r8.
/// The check covers every byte the hook moves (14: the entry and its first call, whose rel32 ilhook relocates).
const STORY_DISTANCE_TEST_OFFSET: usize = 0x1_4057_b770 - 0x1_4000_0000;
const STORY_DISTANCE_TEST_PROLOGUE: [u8; 14] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xD9, 0xE8, 0x72, 0xFF, 0xFF, 0xFF];
/// `CS::EcTestEventValue`'s test (`0x14057D0D0`, vtable `0x142A613C0` slot 1; static, read-only): +0x28 the first flag,
/// +0x2C bits (u8), +0x2D comparison (u8: 0 ==, 1 !=, 2 >, 3 <, 4 >=, 5 <=), +0x30 the target; verdict bit 0 of +0x18;
/// r8 = the asking event (the test reads its map block through it).
const STORY_VALUE_TEST_OFFSET: usize = 0x1_4057_d0d0 - 0x1_4000_0000;
const STORY_VALUE_TEST_PROLOGUE: [u8; 20] =
    [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x6C, 0x24, 0x10, 0x48, 0x89, 0x74, 0x24, 0x18, 0x57, 0x48, 0x83, 0xEC, 0x30];

/// A restart generation: (this game's load number, world resets seen).
type StoryGen = (u32, u32);

/// A story rest event's tests as the game last answered them in the current generation (None = not asked yet).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct StoryVerdicts {
    my_world: Option<bool>,
    resting: Option<bool>,
    near: [Option<bool>; 8],
    /// A distance test whose target is none of the eight graces: (entity, verdict).
    other: Option<(u32, bool)>,
    /// The counter tests: == 2 and >= 3.
    counter_two: Option<bool>,
    counter_three: Option<bool>,
}

/// One test of a story rest event, as its hook saw it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum StoryTest {
    /// "Is this my world", with this game's resting flag read in the same call.
    MyWorld { verdict: bool, resting: Option<bool> },
    Distance { target: u32, verdict: bool },
    Value { flag: u32, compare: u8, target: u32, verdict: bool },
}

/// One watched event's verdicts.
#[derive(Clone, Debug, Default, PartialEq)]
struct StoryRest {
    event: u32,
    generation: Option<StoryGen>,
    /// Restarts inside the generation found by [`STORY_RESTART_GAP`] (0 = its first run).
    restart: u32,
    /// When the event last asked a test.
    last_test: Option<std::time::Instant>,
    now: StoryVerdicts,
    written: Option<StoryVerdicts>,
}

impl StoryRest {
    /// Note one test asked at `at` (pure): a new generation, or a restart inside it (a test after
    /// [`STORY_RESTART_GAP`] without one), starts over (nothing asked, nothing written).
    fn note(&mut self, generation: StoryGen, at: std::time::Instant, test: StoryTest) {
        let restarted = self.generation == Some(generation)
            && self.last_test.is_some_and(|last| at.saturating_duration_since(last) >= STORY_RESTART_GAP);
        if self.generation != Some(generation) || restarted {
            self.restart = if restarted { self.restart + 1 } else { 0 };
            self.generation = Some(generation);
            self.now = StoryVerdicts::default();
            self.written = None;
        }
        self.last_test = Some(at);
        match test {
            StoryTest::MyWorld { verdict, resting } => {
                self.now.my_world = Some(verdict);
                self.now.resting = resting;
            }
            StoryTest::Distance { target, verdict } => match STORY_REST_GRACES.iter().position(|g| *g == target) {
                Some(i) => self.now.near[i] = Some(verdict),
                None => self.now.other = Some((target, verdict)),
            },
            StoryTest::Value { flag, compare, target, verdict } if flag == STORY_REST_COUNTER => match (compare, target) {
                (0, 2) => self.now.counter_two = Some(verdict),
                (4, 3) => self.now.counter_three = Some(verdict),
                _ => {}
            },
            StoryTest::Value { .. } => {}
        }
    }

    /// The line to write now, if one is due (pure): the generation's first answers, then every change.
    fn take_line(&mut self) -> Option<String> {
        let generation = self.generation?;
        if !story_line_due(self.written.as_ref(), &self.now) {
            return None;
        }
        self.written = Some(self.now);
        Some(story_rest_text(self.event, generation, self.restart, &self.now))
    }
}

static STORY_REST: std::sync::Mutex<Option<Vec<StoryRest>>> = std::sync::Mutex::new(None);

/// Whether a story rest line is due (pure): something was asked, and it differs from the last line of this generation.
fn story_line_due(written: Option<&StoryVerdicts>, now: &StoryVerdicts) -> bool {
    *now != StoryVerdicts::default() && written != Some(now)
}

/// Kleene AND of the parts (pure): false if any is false, true if all are true, else unknown.
fn all3(parts: &[Option<bool>]) -> Option<bool> {
    if parts.contains(&Some(false)) {
        Some(false)
    } else if parts.iter().all(|p| *p == Some(true)) {
        Some(true)
    } else {
        None
    }
}

/// Kleene OR of the parts (pure): true if any is true, false if all are false, else unknown.
fn any3(parts: &[Option<bool>]) -> Option<bool> {
    if parts.contains(&Some(true)) {
        Some(true)
    } else if parts.iter().all(|p| *p == Some(false)) {
        Some(false)
    } else {
        None
    }
}

/// Event 950's group 14 from the verdicts (pure): my world AND resting AND near one grace AND (counter == 2 OR >= 3 OR
/// near grace 2 OR near grace 6). None while a test it needs was not asked in this generation.
fn story_rest_passes(v: &StoryVerdicts) -> Option<bool> {
    let near_any = any3(&v.near);
    let counter_or_grace =
        any3(&[v.counter_two, v.counter_three, v.near[STORY_REST_NO_COUNTER[0]], v.near[STORY_REST_NO_COUNTER[1]]]);
    all3(&[v.my_world, v.resting, near_any, counter_or_grace])
}

fn bit3(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "1",
        Some(false) => "0",
        None => "?",
    }
}

/// The verdict line (pure). The generation reads `L{load}.{world resets}.{restart inside them}`.
fn story_rest_text(event: u32, generation: StoryGen, restart: u32, v: &StoryVerdicts) -> String {
    let near: Vec<String> = v.near.iter().enumerate().map(|(i, n)| format!("{} {}", i + 1, bit3(*n))).collect();
    let other = v.other.map(|(e, n)| format!(", near entity {e} {}", u8::from(n))).unwrap_or_default();
    let outcome = match story_rest_passes(v) {
        Some(true) => "passes",
        Some(false) => "ends (unless a test changes inside its 3 s wait)",
        None => "unknown (a test it needs was not asked yet)",
    };
    format!(
        "solo_rules: story rest event {event}, reset generation L{}.{}.{restart}: my world {}, resting ({STORY_REST_FLAG}) {}, near grace {}{other}, counter {STORY_REST_COUNTER} (==2) {} (>=3) {} -> {outcome}",
        generation.0,
        generation.1,
        bit3(v.my_world),
        bit3(v.resting),
        near.join(" "),
        bit3(v.counter_two),
        bit3(v.counter_three),
    )
}

/// The watched story event asking a test, if `event` is one (an aligned `CSEmkEventIns` whose id is listed).
fn story_event(event: usize) -> Option<u32> {
    if !event.is_multiple_of(8) {
        return None;
    }
    event_of(event).map(|(id, _)| id).filter(|id| STORY_REST_WATCH.contains(id))
}

/// Whether `id` is a watched story rest event (door_watch dumps it whole).
pub(crate) fn story_rest_event(id: u32) -> bool {
    STORY_REST_WATCH.contains(&id)
}

/// A world reset ran on this game (flag_sync::after_world_reset, its own or a followed one): a new restart generation.
pub(crate) fn story_rest_world_reset() {
    STORY_RESETS.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut watch) = GUEST_REST_WATCH.try_lock()
        && let Some(w) = watch.as_mut()
        && w.reset_at.is_none()
    {
        w.reset_at = Some(std::time::Instant::now());
    }
}

/// Spec 2026-12-09/01 (PORT item 158), probe only (with `melina_watch`): a guest's rest at one of event 950's graces, and
/// whether this game's event 950 asked its tests after the reset that rest brought.
/// Build 25's session: the guest's 950 asked no test in the host's world after its load L2 (the host's did at every
/// reset); a client load starts it since build 27.
#[derive(Clone, Copy, Debug)]
struct GuestRestWatch {
    /// The grace (index into [`STORY_REST_GRACES`]).
    grace: usize,
    armed_at: std::time::Instant,
    /// The restart generation when the rest came (a later one is the rest's reset).
    generation: StoryGen,
    /// When the next world reset ran here.
    reset_at: Option<std::time::Instant>,
}

static GUEST_REST_WATCH: std::sync::Mutex<Option<GuestRestWatch>> = std::sync::Mutex::new(None);
/// How long after the rest's world reset event 950's tests are waited for (it waits 3 s, its tests every frame).
const GUEST_REST_AFTER_RESET: std::time::Duration = std::time::Duration::from_secs(6);
/// The longest the probe waits for the rest's world reset.
const GUEST_REST_MAX: std::time::Duration = std::time::Duration::from_secs(20);

/// The index of the grace whose respawn id (bonfireEntityId + 1000, grace_watch) is `respawn`, if it is one of event
/// 950's (pure). Build 25: the guest's rest at Gatefront read respawn id 1042372950 (grace 6, entity 1042371950).
fn story_grace_index(respawn: u32) -> Option<usize> {
    let entity = respawn.checked_sub(1000)?;
    STORY_REST_GRACES.iter().position(|g| *g == entity)
}

/// Whether the guest-rest probe's verdict line is due (pure): [`GUEST_REST_AFTER_RESET`] after the rest's reset, or
/// [`GUEST_REST_MAX`] after the rest with no reset.
fn guest_rest_probe_due(armed_for: std::time::Duration, since_reset: Option<std::time::Duration>) -> bool {
    since_reset.is_some_and(|d| d >= GUEST_REST_AFTER_RESET) || armed_for >= GUEST_REST_MAX
}

/// Whether event 950 asked a test after the rest (pure): its generation is a later one than the rest's (same load, more
/// resets) and its last test came after the rest.
fn asked_after_rest(entry: Option<(StoryGen, bool)>, rest: StoryGen) -> bool {
    entry.is_some_and(|(g, after)| after && g.0 == rest.0 && g.1 > rest.1)
}

/// From the guest's rest (gate_rest_wait, game thread): a rest at one of event 950's graces is logged and watched
/// (`melina_watch`); the event itself decides, as in the guest's own world.
fn story_guest_rest() {
    let Some((respawn, d)) = crate::grace_watch::rest_grace() else { return };
    let Some(grace) = story_grace_index(respawn) else { return };
    if !live(Live::MelinaWatch) {
        return;
    }
    let met = bit3(crate::flag_sync::read_flag(unseamless_core::melina::MET));
    let generation = (crate::world_load::seq(), STORY_RESETS.load(Ordering::Relaxed));
    if let Ok(mut watch) = GUEST_REST_WATCH.try_lock() {
        *watch = Some(GuestRestWatch { grace, armed_at: std::time::Instant::now(), generation, reset_at: None });
    }
    if crate::door_watch::cap_open(&STORY_REST_LOGS, STORY_REST_LOG_MAX)
        && crate::door_watch::take_line(&STORY_REST_LOGS, STORY_REST_LOG_MAX, "solo_rules: story rest verdicts")
    {
        log::info!(
            "melina_story: guest rest at grace {} {d:.2} m (951 {met}) -> {}",
            grace + 1,
            if own_scenes_on() { "its own event 950 decides" } else { "the host's world (guest_rest_story off, or the scene handler differs)" }
        );
    }
}

/// Every frame (from [`story_rest_tick`]): the watched guest rest's verdict line once it is due.
fn guest_rest_probe_tick() {
    let Some(w) = GUEST_REST_WATCH.try_lock().ok().and_then(|w| *w) else { return };
    if !guest_rest_probe_due(w.armed_at.elapsed(), w.reset_at.map(|t| t.elapsed())) {
        return;
    }
    if let Ok(mut watch) = GUEST_REST_WATCH.try_lock() {
        *watch = None;
    }
    let entry = STORY_REST.try_lock().ok().and_then(|g| {
        g.as_ref()?.iter().find(|s| s.event == 950).and_then(|s| Some((s.generation?, s.last_test.is_some_and(|t| t >= w.armed_at))))
    });
    let text = if asked_after_rest(entry, w.generation) {
        "asked (its verdict line above)".to_string()
    } else if crate::flag_sync::read_flag(unseamless_core::melina::MET) == Some(true) {
        "none asked: 951 is on here (event 950 ends at its first instruction)".to_string()
    } else if w.reset_at.is_some() {
        format!("none asked within {} s of the reset (the event does not run in this world)", GUEST_REST_AFTER_RESET.as_secs())
    } else {
        format!("no world reset within {} s of the rest", GUEST_REST_MAX.as_secs())
    };
    if crate::door_watch::take_line(&STORY_REST_LOGS, STORY_REST_LOG_MAX, "solo_rules: story rest verdicts") {
        log::info!("melina_story: guest 950 verdicts at its restart after the rest at grace {}: {text}", w.grace + 1);
    }
}

// ---- Spec 2026-12-28/07 (`guest_rest_story`, 209, PORT item 192): a guest's rest is its own ----
//
// Two events play a scene off a rest (own_scene::OWN_SCENE_EVENTS). On a guest their "is this my world" answers yes, their
// sync bit goes off (nobody's meeting starts or answers another's), and boss_intro plays their scene here. On a client load
// common event 0's 1003[14] guard answers "own world" (log_my_world_now) and draw_watch's bank 2000 hook skips every 2000[0]
// of that event instance behind the guard but 950 and its counters, so they run (and restart at each followed reset) as in
// the guest's own world. No message is involved: a build 27 host is fine. A build 27 guest still asks (kind 70) and still gets
// this host's answer (kind 71).

/// Progress kind 70: a build 27 guest rested at one of 950's graces.
pub(crate) const KIND_REST_STORY: u8 = 70;
/// Progress kind 71: the host's answer to that guest.
pub(crate) const KIND_REST_STORY_ANSWER: u8 = 71;
/// This module's own lines.
const REST_STORY_LOG_MAX: u32 = 60;
static REST_STORY_LOGS: AtomicU32 = AtomicU32::new(0);
/// The load each of the two events was last said in.
static OWN_SCENE_SAID: [AtomicU32; 2] = [const { AtomicU32::new(u32::MAX) }; 2];

/// B: the common event 0 instance whose guard was answered "own world" (0: none; cleared when a load starts), and when
/// (`net_watch::mono_ms`; atomics only: both are read in the bank 2000 hook).
static INIT_EVENT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static INIT_AT_MS: AtomicU64 = AtomicU64::new(0);
/// B's inits run in the same evaluation as the guard (event 0 finishes in the frame its guard passes); an answer older
/// than this skips nothing more.
const INIT_WINDOW: std::time::Duration = std::time::Duration::from_secs(1);
/// B's counts for its line: other inits skipped, 950 started, its counters started; the line is written ~1 s after the answer.
static INIT_SKIPPED: AtomicU32 = AtomicU32::new(0);
static INIT_STARTED: AtomicBool = AtomicBool::new(false);
static INIT_COUNTERS: AtomicU32 = AtomicU32::new(0);
static INIT_LINE_DUE: AtomicBool = AtomicBool::new(false);

fn rest_story_line(text: impl FnOnce() -> String) {
    if crate::door_watch::cap_open(&REST_STORY_LOGS, REST_STORY_LOG_MAX)
        && crate::door_watch::take_line(&REST_STORY_LOGS, REST_STORY_LOG_MAX, "solo_rules: melina_story (guest_rest_story)")
    {
        log::info!("{}", text());
    }
}

/// Whether a guest's rest events are its own: the switch, and boss_intro can play such a scene from start to end.
fn own_scenes_on() -> bool {
    live(Live::GuestRestStory) && crate::boss_intro::own_scene_ready()
}

/// Whether event `id` (running at `event`) is told "this is your world" on this guest because its scene is the resting player's
/// own. Its sync bit (+0x3C bit 1, what the game's own 2000[2] with 0 clears) goes off with that answer: it neither sends nor
/// takes the shared pass (0x31), so two players who rest within its 3 s do not start or answer each other's.
fn own_scene_answers(id: u32, event: usize) -> bool {
    let Some(which) = unseamless_core::own_scene::OWN_SCENE_EVENTS.iter().position(|e| *e == id) else { return false };
    if !is_client() || !own_scenes_on() {
        return false;
    }
    let bits = (event + 0x3c) as *mut u16;
    // SAFETY: the live event object that runs this test (its vtable was checked by `event_of`), on the game thread.
    unsafe { bits.write_volatile(bits.read_volatile() & !2) };
    let load = crate::world_load::seq();
    if OWN_SCENE_SAID[which].swap(load, Ordering::Relaxed) != load {
        rest_story_line(|| format!("own_scene: {id} asks whose world this is - this guest's own; sync bit off"));
    }
    true
}

/// The host, from flag_sync's receiver: a guest rested at one of 950's graces; answer it (whatever this game's switch:
/// answering only reads this game's state).
pub(crate) fn on_rest_story(from: u64, grace: u32, who: &str) {
    if !is_host() {
        return;
    }
    let distance = unseamless_core::melina::parse_rest_word(who);
    let view = unseamless_core::melina::HostView {
        alive: own_hp().is_some_and(|hp| hp > 0),
        loading: crate::join_speed::in_load(),
        scene: crate::cutscene_watch::playing(),
        fight: crate::boss_rules::fight_on(),
    };
    let answer = unseamless_core::melina::rest_story_answer(view);
    crate::progress::report(KIND_REST_STORY_ANSWER, grace, unseamless_core::melina::answer_word(from, answer));
    let text = match answer {
        unseamless_core::melina::RestAnswer::Ready => "ready".to_string(),
        unseamless_core::melina::RestAnswer::Busy(why) => format!("busy({})", why.code()),
    };
    rest_story_line(|| {
        format!(
            "melina_story: {} rested at grace {} {} m -> host {text}",
            unseamless_core::diagnostics::peer_tag(from),
            grace + 1,
            distance.map_or("?".to_string(), |d| format!("{d:.2}"))
        )
    });
}

/// B (game thread, inside common event 0's guard): whether the guard answers "own world" now. Any other answer of the
/// guard disarms the skips.
fn story_client_load(event: usize, operand: u8, game_ends: bool) -> bool {
    let block = peek::<u32>(event + 0x7c);
    if block != u32::MAX {
        return false;
    }
    let answer = crate::draw_watch::inits_hooked()
        && unseamless_core::melina::client_load_answer(
            own_scenes_on(),
            is_client(),
            crate::flag_sync::read_flag(unseamless_core::melina::MET),
            unseamless_core::melina::COMMON_EVENT,
            block,
            operand,
            game_ends,
        );
    if !answer {
        INIT_EVENT.store(0, Ordering::Relaxed);
        return false;
    }
    INIT_AT_MS.store(crate::net_watch::mono_ms(), Ordering::Relaxed);
    INIT_SKIPPED.store(0, Ordering::Relaxed);
    INIT_STARTED.store(false, Ordering::Relaxed);
    INIT_COUNTERS.store(0, Ordering::Relaxed);
    INIT_EVENT.store(event, Ordering::Relaxed);
    INIT_LINE_DUE.store(true, Ordering::Relaxed);
    true
}

/// B (draw_watch's bank 2000 hook, game thread): whether the 2000 instruction `event` runs now is skipped. Only the
/// common event 0 instance B answered in the last [`INIT_WINDOW`] of this load, re-checked as the arm checked it
/// (event 0, block -1), and only its inits after the own-world guard (the pre-guard inits vanilla starts on clients
/// always run); one atomic for every other event. Atomics only (no lock).
pub(crate) fn story_init_skip(event: usize) -> bool {
    let armed = INIT_EVENT.load(Ordering::Relaxed);
    if armed == 0 || armed != event {
        return false;
    }
    let age = crate::net_watch::mono_ms().saturating_sub(INIT_AT_MS.load(Ordering::Relaxed));
    if age > INIT_WINDOW.as_millis() as u64 {
        INIT_EVENT.store(0, Ordering::Relaxed);
        return false;
    }
    // The address may hold another instance by now (a freed and reused event): the same tests as the arm.
    let Some((id, _)) = event_of(event) else { return false };
    let block = peek::<u32>(event + 0x7c);
    let Some((bank, index, words)) = crate::draw_watch::script_args(event, 2) else { return false };
    if bank != 2000 || index != 0 {
        return false;
    }
    let slot = words.first().map_or(u32::MAX, |w| w & 0xffff);
    let init = words.get(1).copied().unwrap_or(0);
    // The instruction's position in the event ([r8+0xD0], as dump_event numbers it).
    let position = crate::door_watch::current_index(event);
    let skip = unseamless_core::own_scene::init_skip(id, block, position, slot, init, true);
    if skip {
        INIT_SKIPPED.fetch_add(1, Ordering::Relaxed);
    } else if slot == unseamless_core::melina::STORY_SLOT && init == unseamless_core::melina::STORY_EVENT {
        INIT_STARTED.store(true, Ordering::Relaxed);
    } else if init == unseamless_core::own_scene::COUNTER_EVENT {
        INIT_COUNTERS.fetch_add(1, Ordering::Relaxed);
    }
    skip
}

/// A load starts (world_load's tick, this game's player active -> inactive): no arm of B outlives its load.
pub(crate) fn story_load_started() {
    INIT_EVENT.store(0, Ordering::Relaxed);
}

/// 950's counter (flags 955-957) goes up on a guest when it finds a grace in the host's world, by a write that does not pass
/// the setter flag_sync watches; at home that grace reads as found, so its counter there would never count it. Once a second, on
/// a guest that has not met her: the own save's counter follows upwards.
fn story_counter_home() {
    static LOOKED_MS: AtomicU64 = AtomicU64::new(0);
    let now = crate::net_watch::mono_ms();
    if now.saturating_sub(LOOKED_MS.load(Ordering::Relaxed)) < 1000 {
        return;
    }
    LOOKED_MS.store(now, Ordering::Relaxed);
    let away = is_client() && crate::flag_sync::this_world_type() != 0 && !crate::join_speed::in_load();
    if !away || !own_scenes_on() || crate::flag_sync::read_flag(unseamless_core::melina::MET) != Some(false) {
        return;
    }
    let value = |read: fn(u32) -> Option<bool>| unseamless_core::own_scene::counter(unseamless_core::own_scene::COUNTER_FLAGS.map(read));
    let (here, home) = (value(crate::flag_sync::read_flag), value(crate::flag_sync::home_value));
    let write = unseamless_core::own_scene::counter_home(here, home);
    if !write.is_empty() {
        for (id, on) in write {
            crate::flag_sync::home_write(id, on);
        }
        rest_story_line(|| format!("melina_story: her grace counter {home:?} -> {here:?} in this character's own world"));
    }
}

/// Every frame (game thread): B's line once its inits ran, and the counter's own world.
fn rest_story_tick() {
    if INIT_LINE_DUE.load(Ordering::Relaxed)
        && crate::net_watch::mono_ms().saturating_sub(INIT_AT_MS.load(Ordering::Relaxed)) >= 1000
    {
        INIT_LINE_DUE.store(false, Ordering::Relaxed);
        let (started, skipped) = (INIT_STARTED.load(Ordering::Relaxed), INIT_SKIPPED.load(Ordering::Relaxed));
        let counters = INIT_COUNTERS.load(Ordering::Relaxed);
        rest_story_line(|| {
            format!(
                "melina_story: common event 0 on a client load: 950 {} and {counters} counters (960) started, {skipped} others skipped",
                if started { "started" } else { "not started (event 0 ended before its init: flag 2052?)" }
            )
        });
    }
    story_counter_home();
}

fn story_note(event: u32, test: StoryTest) {
    let generation = (crate::world_load::seq(), STORY_RESETS.load(Ordering::Relaxed));
    let at = std::time::Instant::now();
    let Ok(mut guard) = STORY_REST.try_lock() else { return };
    let list = guard.get_or_insert_with(Vec::new);
    let slot = match list.iter().position(|s| s.event == event) {
        Some(slot) => slot,
        None => {
            list.push(StoryRest { event, ..StoryRest::default() });
            list.len() - 1
        }
    };
    list[slot].note(generation, at, test);
}

/// From the "is my world" log (game thread): a watched event's verdict, with this game's resting flag read now.
fn story_my_world(event: usize, verdict: bool) {
    if !live(Live::MelinaWatch) {
        return;
    }
    if let Some(id) = story_event(event) {
        story_note(id, StoryTest::MyWorld { verdict, resting: crate::flag_sync::read_flag(STORY_REST_FLAG) });
    }
}

fn log_story_distance(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    if live(Live::MelinaWatch) {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let this = r.rcx as usize;
            if this < 0x10000 {
                return;
            }
            if let Some(id) = story_event(r.r8 as usize) {
                let verdict = peek::<u8>(this + 0x18) & 1 != 0;
                story_note(id, StoryTest::Distance { target: peek::<u32>(this + 0x30), verdict });
            }
        }));
    }
    // Spec 2026-12-28/04 (`party_place`, `boss_start_any_player`): any member's body counts (party_view.rs).
    let _ = catch_unwind(AssertUnwindSafe(|| crate::party_view::distance_test(r.rcx as usize, r.r8 as usize)));
    // Spec 2026-12-09/07 (`npc_sign_anywhere`): the sign event's area test, by any player (sign_watch.rs).
    let _ = catch_unwind(AssertUnwindSafe(|| crate::sign_watch::region_test(r.rcx as usize, r.r8 as usize)));
    ret as usize
}

fn log_story_value(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    if live(Live::MelinaWatch) {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let this = r.rcx as usize;
            if this < 0x10000 {
                return;
            }
            if let Some(id) = story_event(r.r8 as usize) {
                let test = StoryTest::Value {
                    flag: peek::<u32>(this + 0x28),
                    compare: peek::<u8>(this + 0x2d),
                    target: peek::<u32>(this + 0x30),
                    verdict: peek::<u8>(this + 0x18) & 1 != 0,
                };
                story_note(id, test);
            }
        }));
    }
    ret as usize
}

/// Every frame (game thread, outside the scripts' tests): the watched events' due lines, at most
/// [`STORY_REST_LOG_MAX`] a game and one cap line.
fn story_rest_tick() {
    if !live(Live::MelinaWatch) || !crate::door_watch::cap_open(&STORY_REST_LOGS, STORY_REST_LOG_MAX) {
        return;
    }
    guest_rest_probe_tick();
    let lines: Vec<String> = {
        let Ok(mut guard) = STORY_REST.try_lock() else { return };
        let Some(list) = guard.as_mut() else { return };
        list.iter_mut().filter_map(StoryRest::take_line).collect()
    };
    for line in lines {
        if crate::door_watch::take_line(&STORY_REST_LOGS, STORY_REST_LOG_MAX, "solo_rules: story rest verdicts") {
            log::info!("{line}");
        }
    }
}

fn log_map_owner(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    // Spec 2026-12-07b/04 item 1 (`hook_timing`): this hook's own part, timed until it returns.
    let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::OtherCondition);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let this = r.rcx as usize;
        if this >= 0x10000 {
            let expected = peek::<u8>(this + 0x28);
            let block = peek::<u32>(r.r8 as usize + 0x7c);
            // A script the guest works by hand (solo_feel::own_world_event) gets the single-player answer: with no
            // session the test reads "may update" (`cmp byte [this+28h],1` at 0x14057F712).
            if let Some((id, _)) = event_of(r.r8 as usize)
                && crate::solo_feel::own_world_event(id, r.r8 as usize)
            {
                let flags = (this + 0x18) as *mut u8;
                // SAFETY: the live condition object the game just evaluated (its flags byte, verdict in bit 0).
                unsafe { flags.write_volatile((flags.read_volatile() & 0xFE) | u8::from(expected == 1)) };
            }
            let verdict = u64::from(peek::<u8>(this + 0x18) & 1);
            log_condition("is my map owner", r.r8 as usize, u64::from(expected) | u64::from(block) << 8, verdict, || {
                format!("expected {expected} block {block:#x} SM+8={:#x}", session_word())
            });
            // Build 19 never dumped 90005680, which asks only this (live switch `script_watch`).
            if live(Live::ScriptWatch) {
                dump_world_script(r.r8 as usize);
            }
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

/// Env 56 (static analysis): "the player is in this NPC's talk area and pressed it"; its answer starts a
/// conversation. The env's talk instance is at `env+0x18`.
const TALK_START_ENV: u32 = 56;
/// Env 37 (grace usable) and env 38 (grace level), the grace talk queries ([`GRACE_QUERY_OFFSET`]): a talk script that
/// asks them is taken for a grace's talk (melina_watch's talk script names).
const GRACE_TALK_ENVS: [u32; 2] = [37, 38];
/// Env 19: "is this player a client?" (`[talkEnv+0x21]`, see the talk client check in [`tick`]).
const TALK_CLIENT_ENV: u32 = 19;
static TALK_CLIENT_ANSWERS: AtomicU32 = AtomicU32::new(0);

/// The question's id (its vtable `+8` getter), if readable.
fn talk_question_id(question: usize) -> Option<u32> {
    let vtable = peek::<usize>(question);
    let getter = if vtable >= 0x10000 { peek::<usize>(vtable + 8) } else { 0 };
    if question < 0x10000 || getter < 0x10000 {
        return None;
    }
    // SAFETY: the question's own id getter, which the dispatcher itself calls first.
    Some(unsafe { std::mem::transmute::<usize, extern "win64" fn(usize) -> u32>(getter)(question) })
}

/// An integer argument of a talk question, read as the dispatcher reads it: the question's virtual at +0x18 with
/// (question, 16 bytes for the value, the argument's index from 1) answers where the value is, its type at +8 (1 a
/// float, 2 an integer; 3 a string holds a reference, which these questions never pass). Asked while the question lives.
fn talk_question_int(question: usize, index: u32) -> Option<i32> {
    let get = peek::<usize>(peek::<usize>(question) + 0x18);
    if get < 0x10000 {
        return None;
    }
    #[repr(C, align(16))]
    struct Value([u64; 4]);
    let mut value = Value([0; 4]);
    // SAFETY: the question's own argument getter, called as the dispatcher called it for this same question a moment ago
    // on this thread (static, `0x140EA5832`), with room for the 16-byte value.
    let at = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, *mut Value, u32) -> usize>(get)(question, &mut value, index) };
    match peek::<u32>(at + 8) {
        1 => Some(peek::<f32>(at) as i32),
        2 => Some(peek::<i32>(at)),
        _ => None,
    }
}

fn log_talk_env(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    // Spec 2026-12-07b/04 item 1 (`hook_timing`, review): this hook's own parts, before and after the original.
    let started = crate::net_watch::hook_clock();
    // One talker at a time: while the other player talks to this NPC, this game's player cannot start a
    // conversation with it (the area check and the press are not run, so no prompt). Attacks are not
    // talk questions: hitting the NPC still interrupts the talker's conversation.
    let blocked = catch_unwind(AssertUnwindSafe(|| {
        let (env, result) = (r.rcx as usize, r.rdx as usize);
        env >= 0x10000
            && result >= 0x10000
            && talk_question_id(r.r8 as usize) == Some(TALK_START_ENV)
            && (crate::talk_sync::busy_elsewhere(peek::<usize>(env + 0x18))
                // Spec 2026-12-07c/07 decision 4: the mirrored Melina is listen-only (no talk starts on her instance).
                || crate::melina_mirror::refuse_talk_start(peek::<usize>(env + 0x18)))
    }))
    .unwrap_or(false);
    if blocked {
        let result = r.rdx as usize;
        // SAFETY: the dispatcher's result slot (i32 value, type at +8), which it writes the same way.
        unsafe {
            (result as *mut i32).write_volatile(0);
            ((result + 8) as *mut u32).write_volatile(2);
        }
        // docs/plans/2026-12-06/12-grace-after-leave-probe.md (live switch `leave_watch`, log only): out of a session
        // while leave_watch is armed, a grace script's button refused here is one of its lines.
        if crate::leave_watch::armed() {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let env = r.rcx as usize;
                if !in_session() {
                    crate::leave_watch::on_talk(env, TALK_START_ENV, 0, peek::<u8>(env + 0x21), peek::<u8>(env + 0x22), true);
                }
            }));
        }
        // docs/plans/2026-12-07c/05 (`grace_gate_watch`): the same refusal in a session while a gate arm runs.
        if crate::leave_watch::gate_armed() {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let env = r.rcx as usize;
                crate::leave_watch::on_gate_talk(env, TALK_START_ENV, i32::MIN, peek::<u8>(env + 0x21), peek::<u8>(env + 0x22));
            }));
        }
        if let Some(started) = started {
            crate::net_watch::hook_time(crate::net_watch::HookSlot::OtherCondition, started);
        }
        return result;
    }
    let before = crate::net_watch::hook_part(started);
    let ret = call_original(r, ori);
    let _timer = crate::net_watch::HookTimer::start_with(crate::net_watch::HookSlot::OtherCondition, before);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let (script, result, question) = (r.rcx as usize, r.rdx as usize, r.r8 as usize);
        if script < 0x10000 || result < 0x10000 || question < 0x10000 {
            return;
        }
        // Out of a session only while leave_watch is armed (spec 12): its own lines below, nothing else of this hook;
        // and docs/plans/2026-12-06/13-session-side-fixes.md item 1 (review): outside a session the grace talk's ESD id
        // is learned (below), so a Golden Seed used before this process's first session is told apart too.
        let session = in_session();
        let learn_grace = !session && live(Live::NoGraceGiftCopy);
        if !session && !crate::leave_watch::armed() && !learn_grace && !crate::leave_watch::gate_armed() {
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
        // Spec 12 (live switch `leave_watch`): the grace questions (env 37, 38) and the button (env 56) with the script's
        // env +0x21 (client) and +0x22 (the talker's button gate), out of a session after a leave or an own-world load.
        if !session {
            if crate::leave_watch::armed() {
                let (env21, env22) = (peek::<u8>(script + 0x21), peek::<u8>(script + 0x22));
                crate::leave_watch::on_talk(script, id, peek::<i32>(result), env21, env22, false);
            }
            // docs/plans/2026-12-07c/05 (`grace_gate_watch`): the session-end arm runs out of a session.
            if crate::leave_watch::gate_armed() {
                crate::leave_watch::on_gate_talk(script, id, peek::<i32>(result), peek::<u8>(script + 0x21), peek::<u8>(script + 0x22));
            }
            if learn_grace && GRACE_TALK_ENVS.contains(&id) {
                crate::flag_sync::note_grace_talk_esd(peek::<i32>(script + 0x10));
            }
            return;
        }
        // docs/plans/2026-12-09/08 (the press probe, log only): who asked env 56 (the interact button) last.
        if id == 56 {
            let answer = peek::<i32>(result);
            crate::leave_watch::note_env56(script, peek::<i32>(script + 0x10), answer, || talk_question_int(question, 1));
        }
        // docs/plans/2026-12-07c/05 (`grace_gate_watch`, log only): in a session while a gate arm runs, the grace
        // prompt's talk answers (env 19, 26, 37, 38, 56) and the script's env +0x21 / +0x22.
        if crate::leave_watch::gate_armed() {
            crate::leave_watch::on_gate_talk(script, id, peek::<i32>(result), peek::<u8>(script + 0x21), peek::<u8>(script + 0x22));
        }
        // Build 21 (live switch `melina_watch`, log only): a script that asks the grace questions (env 37 usable, env
        // 38 level) is the grace's talk; its talk instance (`env+0x18`) is remembered so talk_sync can name it.
        if GRACE_TALK_ENVS.contains(&id) && live(Live::MelinaWatch) {
            crate::talk_sync::note_grace_talk(peek::<usize>(script + 0x18));
        }
        // docs/plans/2026-12-06/13-session-side-fixes.md item 1: the talk ESD id of a script that asks a grace question
        // (the env's +0x10, the TalkScript constructor's ESD id argument) is a grace's talk: its gives are not copied.
        if GRACE_TALK_ENVS.contains(&id) {
            crate::flag_sync::note_grace_talk_esd(peek::<i32>(script + 0x10));
        }
        // Env 19 ("is this player a client?", `[talkEnv+0x21]`): the flag is only ever set, so a script that
        // read it in the instant before the per-frame switch (tick) kept "client" until it was rebuilt. A
        // guest in a session gets "no" here too, as the switch intends (live switch `guest_grace_usable`).
        if id == TALK_CLIENT_ENV && peek::<i32>(result) != 0 && is_client() && live(Live::GuestGraceUsable) {
            // SAFETY: the dispatcher's result slot (i32 value), just written by the original the same way.
            unsafe { (result as *mut i32).write_volatile(0) };
            let n = TALK_CLIENT_ANSWERS.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 5 || n.is_multiple_of(10_000) {
                log::info!("solo_rules: a talk script asked whether this guest is a client: answered no — #{n}");
            }
        }
        // docs/plans/2026-12-08/06-spirit-ashes-in-co-op.md decision 1 (live switch `spirit_stones`): a rebirth
        // monument's env 234 ("a multiplayer session is on") reads 0 (the env 19 precedent); monuments are learned from
        // their own questions, and other scripts asking env 234 are logged once per ESD id.
        if live(Live::SpiritStones) {
            let esd = peek::<i32>(script + 0x10);
            if crate::features::summons::talk_answer(esd, id, peek::<i32>(result), || talk_script_id(script).1) {
                // SAFETY: the dispatcher's result slot (i32 value), just written by the original the same way.
                unsafe { (result as *mut i32).write_volatile(0) };
            }
        }
        let (value, kind) = (peek::<i32>(result), peek::<u32>(result + 8));
        // 2026-12-02: a grace script's env 1 (a number that changes every frame, type 1) and env 15 (asked with
        // two arguments in turn) filled the whole condition log 85 s into the session, and the door's
        // conditions were never logged. Number answers are skipped; talk lines have their own budget.
        if kind == 1 {
            return;
        }
        // Spec 2026-12-06/07 probe 3 (live switch `talk_watch`, log only): a boss's talk script's questions (env 52 /
        // 235 / 19 are answered "solo" globally), once per (instance, env, answer) a load, outside the question budget.
        if live(Live::TalkWatch) {
            crate::talk_sync::note_boss_question(peek::<usize>(script + 0x18), id, value);
        }
        // docs/plans/2026-12-07c/11-logs-that-last-and-fewer-hitches.md (live switch `log_budgets`): the script's ESD id
        // and block name the line (build 23's lines named the script by pointer only).
        let talk = live(Live::LogBudgets).then(|| talk_script_id(script));
        if live(Live::ScriptWatch) {
            log_talk_line(script, id, value, kind, talk);
            return;
        }
        log_condition("talk question", 0, (script as u64) << 8 ^ u64::from(id), u64::from(value as u32), || match talk {
            Some((esd, block)) => format!("script {script:#x} {} env {id} answer {value} (type {kind})", talk_id_text(esd, block)),
            None => format!("script {script:#x} env {id} answer {value} (type {kind})"),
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
    // Spec 2026-12-07b/04 item 1 (`hook_timing`, review): this hook's own parts, before and after the original.
    let started = crate::net_watch::hook_clock();
    let repair = catch_unwind(|| grace_repair_before(r.rcx as usize)).unwrap_or(None);
    if live(Live::GraceMap) {
        crate::grace_map::on_grace_check(r.rcx as usize);
    }
    let before = crate::net_watch::hook_part(started);
    let ret = call_original(r, ori);
    let _timer = crate::net_watch::HookTimer::start_with(crate::net_watch::HookSlot::GraceUsable, before);
    if let Some((entity, flag, before)) = repair {
        let _ = catch_unwind(|| grace_repair_after(entity, flag, before));
    }
    // docs/plans/2026-12-06/12-grace-after-leave-probe.md (live switch `leave_watch`, log only, any lobby state): the
    // grace is remembered; while leave_watch is armed (never in a session) the condition's fields are logged on change.
    if live(Live::LeaveWatch) {
        let _ = catch_unwind(|| crate::leave_watch::on_grace_check(r.rcx as usize));
    }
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
        // docs/plans/2026-12-09/08 decision 4 (`grace_unloaded_unusable`): a grace whose block is not loaded (11101950
        // after the Roundtable's exit trip) is not lifted: the game's own "not usable" stands.
        if unloaded_grace_answer(live_grace_unloaded_unusable(), true, grace_block_of(entity), loaded_blocks_cached().as_deref(), 1) == 0 {
            unloaded_line(entity);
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

/// The touch request: the grace the player asked to light (`0x1401C9460` returns it; `check_condition` lights its own
/// entity when they match, grace_map.rs).
const GRACE_TOUCH_REQUEST_OFFSET: usize = 0x1_43d6_1eb0 - 0x1_4000_0000;
/// A grace's level in this game's own grace list, `0x1401C9B50(&entity) -> u8` (`[0x143D61EE0]+0x88` lookup
/// `0x1401CAAD0`, the item's +0x10; 0 = not lit or not listed). Prologue: push rbx; sub rsp,20h; mov rbx,rcx.
const GRACE_LIST_LEVEL_OFFSET: usize = 0x1_401c_9b50 - 0x1_4000_0000;
const GRACE_LIST_LEVEL_PROLOGUE: [u8; 9] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xD9];
/// The grace manager whose bonfire database (`+0x88`) the level function reads. Review 2026-12-05 (read-only in the
/// executable): with the manager null, `0x1401C9B50` reports an error, loads the global again and reads `+0x88` with
/// no second test; the lookup `0x1401CAAD0` reads the database's list fields before its own test. So a call while
/// either is missing is an access violation, which `catch_unwind` does not catch: both are read first.
const GRACE_MANAGER_OFFSET: usize = 0x1_43d6_1ee0 - 0x1_4000_0000;
const GRACE_MANAGER_DATABASE: usize = 0x88;
/// The bonfire database's lookup `0x1401CAAD0(database, &entity) -> item or null` (the three grace readers
/// `0x1401C9B50` / `0x1401C9BC0` / `0x1401C9AC0` call it and read the item's +0x10 list level, +0x11 usable and +0x12 the
/// level talk env 38 answers; read-only study 2026-12-06, docs/plans/2026-12-06/13-session-side-fixes.md item 4). The
/// boot patch "grace lookup reads this save's list" rewrites its bytes 16-20 only; the guard covers bytes 0-15.
const GRACE_DB_LOOKUP_OFFSET: usize = 0x1_401c_aad0 - 0x1_4000_0000;
const GRACE_DB_LOOKUP_PROLOGUE: [u8; 16] =
    [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x30, 0x48, 0x8B, 0xFA, 0x48, 0x8B, 0xD9];
/// Bonfire entity -> its BonfireWarpParam `eventflagId` (built once the params are loaded).
static GRACE_FLAGS: std::sync::Mutex<Option<std::collections::HashMap<u32, u32>>> = std::sync::Mutex::new(None);
/// (world_load sequence, entities repaired in it): each grace is repaired at most once per load.
static GRACE_REPAIRED: std::sync::Mutex<(u32, Vec<u32>)> = std::sync::Mutex::new((0, Vec::new()));
static GRACE_REPAIR_LOGS: AtomicU32 = AtomicU32::new(0);

fn grace_flag_of(entity: u32) -> Option<u32> {
    let mut guard = GRACE_FLAGS.lock().ok()?;
    if guard.is_none() {
        use eldenring::cs::{BonfireWarpParam, SoloParamRepository};
        let map = crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
            repo.rows::<BonfireWarpParam>()
                .filter(|(_, r)| r.bonfire_entity_id() != 0 && r.eventflag_id() != 0 && r.eventflag_id() != u32::MAX)
                .map(|(_, r)| (r.bonfire_entity_id(), r.eventflag_id()))
                .collect::<std::collections::HashMap<_, _>>()
        })?;
        if map.is_empty() {
            return None;
        }
        *guard = Some(map);
    }
    guard.as_ref()?.get(&entity).copied()
}

/// Whether the level function's manager and its bonfire database are there (both read as pointers).
fn grace_database_ready() -> bool {
    let manager = peek::<usize>(IMAGE_BASE.load(Ordering::Relaxed) + GRACE_MANAGER_OFFSET);
    grace_pointers_ok(manager, peek::<usize>(manager + GRACE_MANAGER_DATABASE))
}

/// The bonfire database when [`grace_database_ready`] (leave_watch.rs walks this save's list in it, read only).
pub(crate) fn grace_database() -> Option<usize> {
    let base = IMAGE_BASE.load(Ordering::Relaxed);
    if base == 0 {
        return None;
    }
    let manager = peek::<usize>(base + GRACE_MANAGER_OFFSET);
    let database = peek::<usize>(manager + GRACE_MANAGER_DATABASE);
    grace_pointers_ok(manager, database).then_some(database)
}

/// A grace's own event flag (BonfireWarpParam `eventflagId`), for leave_watch.rs.
pub(crate) fn grace_flag(entity: u32) -> Option<u32> {
    grace_flag_of(entity)
}

/// [`grace_database_ready`] for the two values read (`peek` gives 0 for an address under 0x10000).
fn grace_pointers_ok(manager: usize, database: usize) -> bool {
    manager >= 0x10000 && database >= 0x10000
}

/// This game's own grace-list level of a grace (0 = not lit there), or None when the lookup moved or the grace
/// manager or its database is missing ([`grace_database_ready`]).
fn grace_list_level(entity: u32) -> Option<u8> {
    let site = IMAGE_BASE.load(Ordering::Relaxed) + GRACE_LIST_LEVEL_OFFSET;
    if !code_reads(site, &GRACE_LIST_LEVEL_PROLOGUE) || !grace_database_ready() {
        return None;
    }
    let id = entity;
    // SAFETY: byte-checked entry; one argument (a pointer to the entity id, as the game's own callers pass
    // `&condition+0x20`), returns the level byte in al. The function does not test its manager or database itself,
    // so both were read just above. Two callers, both on the game thread: the grace check (`grace_repair_before`,
    // inside the game's own check, the world loaded) and the read-back in the solo_rules tick (`grace_readback`,
    // which calls only in a session while this game is not loading: `loading()` / `in_load()`).
    Some(unsafe { std::mem::transmute::<usize, extern "win64" fn(*const u32) -> u8>(site)(&id) })
}

/// This game's bonfire database item of a grace: None when the lookup moved or the manager or database is missing,
/// Some(None) when the grace is not in this game's list, else its +0x10 (list level), +0x11 (usable) and +0x12 (the
/// level talk env 38 answers). Called where [`grace_list_level`] is (the read-back in the tick, not loading).
fn grace_db_item(entity: u32) -> Option<Option<[u8; 3]>> {
    let base = IMAGE_BASE.load(Ordering::Relaxed);
    let site = base + GRACE_DB_LOOKUP_OFFSET;
    if base == 0 || !code_reads(site, &GRACE_DB_LOOKUP_PROLOGUE) || !grace_database_ready() {
        return None;
    }
    let database = peek::<usize>(peek::<usize>(base + GRACE_MANAGER_OFFSET) + GRACE_MANAGER_DATABASE);
    let id = entity;
    // SAFETY: byte-checked entry, called as the game's own grace readers call it (the database, a pointer to the entity
    // id) on the game thread, with the manager and database read as pointers just above ([`grace_database_ready`]).
    let item = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, *const u32) -> usize>(site)(database, &id) };
    if item < 0x10000 {
        return Some(None);
    }
    Some(Some([peek::<u8>(item + 0x10), peek::<u8>(item + 0x11), peek::<u8>(item + 0x12)]))
}

/// [`grace_db_item`] for game_banner's read-back of a partner touch (game thread, not while loading).
pub(crate) fn grace_entry(entity: u32) -> Option<Option<[u8; 3]>> {
    grace_db_item(entity)
}

/// The read-back's database part and verdict (pure): the item's three bytes or why there are none, then whether the
/// repair took: the level at +0x12, which the rest prompt asks for, is above 0 (+0x10 always reads 0; spec 2026-12-28/11).
fn repair_item_text(item: Option<Option<[u8; 3]>>) -> String {
    match item {
        Some(Some([list, usable, level])) => {
            let took = unseamless_core::banners::entry_lit(item) == Some(true);
            let verdict = if took { "repair took" } else { "repair did not take" };
            format!("database item +0x10 {list} +0x11 {usable} +0x12 {} (in this game's list) — {verdict}", level as i8)
        }
        Some(None) => "not in this game's list — repair did not take".to_string(),
        None => "database item ? (no grace list or the lookup does not read as expected) — repair ?".to_string(),
    }
}

/// The "missing" probe's database part with the repair off (pure, docs/plans/2026-12-08/13): whether the lookup finds
/// the grace in this game's list and its three bytes.
fn repair_probe_text(item: Option<Option<[u8; 3]>>) -> String {
    match item {
        Some(Some([list, usable, level])) => format!("in this game's list: yes, +0x10 {list} +0x11 usable {usable} +0x12 {}", level as i8),
        Some(None) => "in this game's list: no".to_string(),
        None => "in this game's list: ? (no grace list or the lookup does not read as expected)".to_string(),
    }
}

/// The read-back line's level text: the level, or why there is none.
fn readback_level_text(level: Option<u8>, database_ready: bool) -> String {
    match (level, database_ready) {
        (Some(l), _) => l.to_string(),
        (None, false) => "? (no grace list in this game right now)".to_string(),
        (None, true) => "? (the level function does not read as expected)".to_string(),
    }
}

/// Test 3 (2026-12-04, live switch `grace_list_repair`): the guest reached the Stranded Graveyard after the host had lit
/// its grace. In the host's world its grace flags read the host's (grace_map's overlay; a grace one player discovers
/// is also written into the other's save, flag_sync), so the grace read "lit" (no "touch" prompt) while the guest's
/// own grace list, which the rest prompt asks (grace level 0x79F -> 0, logs 00:12:47 and 00:13:20), did not have it
/// (no rest either). On 12-03 a guest who got there first lit the same grace itself. The same holds on the host for a
/// grace the guest found first, in every area. So: before a grace's check runs, a grace whose flag reads lit but whose
/// list level is 0 gets the touch request for its entity, so the check lights it the game's own way (list, flag,
/// the own save through grace_map's mirror); the request is put back right after. Once per grace per load.
/// Returns (entity, flag, the request before) when the request was set.
///
/// docs/plans/2026-12-08/13 decision 2 (PORT item 155): the switch ships off. The test is still made and its "missing"
/// line written (once per grace per load, with the database item's bytes), but nothing is written: +0x10, which the
/// game's level function returns, is not the list level (build 24: graces in the list, usable 1, +0x12 at 2 or 4, read 0
/// there), so the repair "did not take" after every load.
fn grace_repair_before(this: usize) -> Option<(u32, u32, u32)> {
    let base = IMAGE_BASE.load(Ordering::Relaxed);
    if this < 0x10000 || base == 0 || !in_session() {
        return None;
    }
    // docs/plans/2026-12-09/08 decision 2 (`partner_touch_request`, research r4): on a guest the same request lights a
    // grace the host's flag alone lit, judged by the entry's +0x12 (the level env 38 and the sit test read), not +0x10.
    let touch_mode = live(Live::PartnerTouchRequest) && is_client();
    let write = live(Live::GraceListRepair) || touch_mode;
    let entity = peek::<u32>(this + 0x20);
    if entity == 0 || entity == u32::MAX {
        return None;
    }
    let before = peek::<u32>(base + GRACE_TOUCH_REQUEST_OFFSET);
    if before != 0 && before != u32::MAX && before != entity {
        return None; // the player is touching another grace right now
    }
    {
        let load = crate::world_load::seq();
        let done = GRACE_REPAIRED.lock().ok()?;
        if done.0 == load && done.1.contains(&entity) {
            return None;
        }
    }
    let flag = grace_flag_of(entity)?;
    if crate::flag_sync::read_flag(flag) != Some(true) {
        return None;
    }
    if touch_mode {
        if unseamless_core::banners::entry_lit(grace_db_item(entity))? {
            return None;
        }
    } else if grace_list_level(entity)? != 0 {
        return None;
    }
    // A guest: only a grace of its own world's era (docs/WORLD-CHANGES-PLAN.md fix 3), as grace_map does on a touch.
    if crate::flag_sync::this_world_type() != 0
        && live_world_changes()
        && !crate::flag_sync::era_ok(flag, |f| crate::flag_sync::home_value(f) == Some(true))
    {
        return None;
    }
    if let Ok(mut done) = GRACE_REPAIRED.lock() {
        let load = crate::world_load::seq();
        if done.0 != load {
            *done = (load, Vec::new());
        }
        done.1.push(entity);
    }
    if !write {
        if GRACE_REPAIR_LOGS.fetch_add(1, Ordering::Relaxed) < 200 {
            log::info!(
                "solo_rules: grace {flag} (entity {entity}) read lit with its +0x10 byte at 0 (the old \"missing\" test; +0x10 is not the list level, PORT item 155) (list {}) — {}; grace_list_repair is off: no touch request",
                crate::leave_watch::grace_list_text(grace_database()),
                repair_probe_text(grace_db_item(entity))
            );
        }
        return None;
    }
    // SAFETY: the game's touch-request word (a u32 global the talk script writes), on the game thread.
    unsafe { ((base + GRACE_TOUCH_REQUEST_OFFSET) as *mut u32).write_volatile(entity) };
    Some((entity, flag, before))
}

fn grace_repair_after(entity: u32, flag: u32, before: u32) {
    let base = IMAGE_BASE.load(Ordering::Relaxed);
    // SAFETY: as in grace_repair_before: the request goes back to what it was.
    unsafe { ((base + GRACE_TOUCH_REQUEST_OFFSET) as *mut u32).write_volatile(before) };
    // The game lights the grace from the request on a later frame: a level read here is always 0 (build 19 said
    // "level now 0" every time; the level read 2 about 3 s later). It is read again in [`grace_readback`].
    if let Ok(mut list) = GRACE_READBACK.lock() {
        readback_push(&mut list, (entity, flag, std::time::Instant::now()));
        GRACE_READBACK_WAITING.store(true, Ordering::Relaxed);
    }
    if GRACE_REPAIR_LOGS.fetch_add(1, Ordering::Relaxed) < 200 {
        // docs/plans/2026-12-07c/05 (decision 10, log only): the list the "missing" test read (its count, first 8).
        log::info!(
            "solo_rules: grace {flag} (entity {entity}) read lit but was missing from this game's grace list (list {}) — the game's own touch was requested (the level is read again in {} s, lobby {:?})",
            crate::leave_watch::grace_list_text(grace_database()),
            GRACE_READBACK_AFTER.as_secs(),
            crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
        );
    }
}

/// Repairs waiting for their level read-back: (entity, flag, when the touch was requested), oldest first.
static GRACE_READBACK: std::sync::Mutex<Vec<(u32, u32, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());
/// The list above is not empty (the tick looks at it without the lock otherwise).
static GRACE_READBACK_WAITING: AtomicBool = AtomicBool::new(false);
const GRACE_READBACK_AFTER: std::time::Duration = std::time::Duration::from_secs(3);
const GRACE_READBACK_MAX: usize = 8;

/// Adds a repair to the read-back list; at most [`GRACE_READBACK_MAX`], the oldest dropped.
fn readback_push(list: &mut Vec<(u32, u32, std::time::Instant)>, entry: (u32, u32, std::time::Instant)) {
    if list.len() >= GRACE_READBACK_MAX {
        list.remove(0);
    }
    list.push(entry);
}

/// The repairs whose [`GRACE_READBACK_AFTER`] has passed at `now`, in order; each comes out once (removed).
fn readback_due(list: &mut Vec<(u32, u32, std::time::Instant)>, now: std::time::Instant) -> Vec<(u32, u32)> {
    let mut due = Vec::new();
    list.retain(|(entity, flag, at)| {
        let ready = now.saturating_duration_since(*at) >= GRACE_READBACK_AFTER;
        if ready {
            due.push((*entity, *flag));
        }
        !ready
    });
    due
}

/// Tick (game thread, twice a second): each grace repair's level, read once 3 s after its touch request, with the list
/// entry that says whether the repair took. Out of a session the list is dropped; during a load of this game it waits.
fn grace_readback(in_session: bool) {
    if !GRACE_READBACK_WAITING.load(Ordering::Relaxed) {
        return;
    }
    let due = {
        let Ok(mut list) = GRACE_READBACK.lock() else { return };
        if !in_session {
            list.clear();
        }
        if in_session && (crate::join_speed::loading() || crate::join_speed::in_load()) {
            return;
        }
        let due = readback_due(&mut list, std::time::Instant::now());
        GRACE_READBACK_WAITING.store(!list.is_empty(), Ordering::Relaxed);
        due
    };
    for (entity, flag) in due {
        let ready = grace_database_ready();
        let level = readback_level_text(if ready { grace_list_level(entity) } else { None }, ready);
        // docs/plans/2026-12-06/13-session-side-fixes.md item 4 (log only): the database item behind the level, and
        // whether the repair took.
        let item = repair_item_text(if ready { grace_db_item(entity) } else { None });
        if GRACE_REPAIR_LOGS.fetch_add(1, Ordering::Relaxed) < 200 {
            // docs/plans/2026-12-07c/05 (decision 10, log only): the level and the list count read back.
            log::info!(
                "solo_rules: grace {flag} (entity {entity}) level {level} 3 s after the repair — {item} (level {level}, list {})",
                crate::leave_watch::grace_list_count_text(if ready { grace_database() } else { None })
            );
            // docs/plans/2026-12-09/08 (`partner_touch_request`): the entry the sit test reads (+0x12), by the request.
            if live(Live::PartnerTouchRequest) && ready {
                let bytes = match grace_db_item(entity) {
                    Some(Some([a, b, c])) => format!("+0x10 {a} +0x11 {b} +0x12 {}", c as i8),
                    Some(None) => "not in this game's list".to_string(),
                    None => "? (no grace list)".to_string(),
                };
                log::info!("grace_list: guest entry {entity} (grace {flag}) {bytes} after light by touch (the flag alone had lit it)");
            }
        }
    }
}

/// docs/plans/2026-12-09/08 decision 4 (pure): the grace-usable answer on a guest: 0 for a grace whose block is known and
/// not among the loaded blocks (the switch on, a Client), else the game's own `answer`. Unknown block or loaded list:
/// the game's own answer.
fn unloaded_grace_answer(switch: bool, client: bool, block: Option<u32>, loaded: Option<&[u32]>, answer: u64) -> u64 {
    match (switch && client, block, loaded) {
        (true, Some(b), Some(list)) if !list.contains(&b) => 0,
        _ => answer,
    }
}

/// Bonfire entity -> its map block (BonfireWarpParam area / grid x / grid z, as the loaded block ids read), built once.
static GRACE_BLOCKS: std::sync::Mutex<Option<std::collections::HashMap<u32, u32>>> = std::sync::Mutex::new(None);

fn grace_block_of(entity: u32) -> Option<u32> {
    if entity == 0 || entity == u32::MAX {
        return None;
    }
    let mut guard = GRACE_BLOCKS.try_lock().ok()?;
    if guard.is_none() {
        use eldenring::cs::{BonfireWarpParam, SoloParamRepository};
        let map = crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
            repo.rows::<BonfireWarpParam>()
                .filter(|(_, r)| r.bonfire_entity_id() != 0)
                .map(|(_, r)| (r.bonfire_entity_id(), (u32::from(r.area_no()) << 24) | (u32::from(r.grid_x_no()) << 16) | (u32::from(r.grid_z_no()) << 8)))
                .collect::<std::collections::HashMap<u32, u32>>()
        })?;
        if map.is_empty() {
            return None;
        }
        *guard = Some(map);
    }
    guard.as_ref()?.get(&entity).copied()
}

/// The loaded block ids, read at most every 250 ms (env 37 is asked every frame by every grace script near).
static LOADED_BLOCKS: std::sync::Mutex<Option<(std::time::Instant, Vec<u32>)>> = std::sync::Mutex::new(None);

pub(crate) fn loaded_blocks_cached() -> Option<Vec<u32>> {
    let mut g = LOADED_BLOCKS.try_lock().ok()?;
    let now = std::time::Instant::now();
    if let Some((at, list)) = g.as_ref()
        && now.saturating_duration_since(*at) < std::time::Duration::from_millis(250)
    {
        return Some(list.clone());
    }
    if crate::join_speed::in_load() || crate::join_speed::loading() {
        return None;
    }
    let list = crate::instant_join::blocks_now()?;
    *g = Some((now, list.clone()));
    Some(list)
}

/// (load, entities) whose "not loaded" line was written (once per grace per load).
static UNLOADED_SAID: std::sync::Mutex<(u32, Vec<u32>)> = std::sync::Mutex::new((0, Vec::new()));

fn unloaded_line(entity: u32) {
    let load = crate::world_load::seq();
    let new = UNLOADED_SAID.try_lock().is_ok_and(|mut g| {
        if g.0 != load {
            *g = (load, Vec::new());
        }
        let new = !g.1.contains(&entity) && g.1.len() < 64;
        if new {
            g.1.push(entity);
        }
        new
    });
    if new {
        log::info!(
            "grace_gate: entity {entity} block {} not loaded - usable 0 (L{load})",
            grace_block_of(entity).map_or("?".to_string(), |b| format!("{b:#x}"))
        );
    }
}

fn log_grace(kind: &'static str, r: &Registers, ret: u64) {
    // Env 37 and env 38 take `rcx` = a pointer to the talk's entity id, a local of the talk dispatcher (`0x140EA4D64`,
    // `0x140EA4E48`): the same address for every grace, so build 21's key (rcx, rdx) let two graces' answers hide each
    // other (spec 12). The entity is part of the key now, always; r8 is not an argument of either function.
    let entity = peek::<u32>(r.rcx as usize);
    crate::leave_watch::on_grace_query(entity);
    log_condition(kind, 0, grace_log_key(r.rcx, r.rdx, entity), ret & 0xffff_ffff, || {
        let gm = peek::<usize>(IMAGE_BASE.load(Ordering::Relaxed) + GAME_MAN_OFFSET);
        format!("entity {entity} rcx {:#x} rdx {:#x} r8 {:#x} world type(+0xBCA) {}", r.rcx, r.rdx, r.r8, peek::<u8>(gm + 0xbca))
    });
}

/// The grace query lines' change key (pure): build 21's (rcx, rdx) and the entity asked about.
fn grace_log_key(rcx: u64, rdx: u64, entity: u32) -> u64 {
    rdx ^ (rcx << 32) ^ u64::from(entity).rotate_left(16)
}

fn log_grace_usable(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let mut ret = call_original(r, ori);
    // docs/plans/2026-12-09/08 decision 4 (`grace_unloaded_unusable`): on a guest, env 37 of a grace whose block is not
    // loaded answers 0 (its entry kept usable from before the trip out).
    if ret & 0xff != 0 && live_grace_unloaded_unusable() {
        ret = catch_unwind(AssertUnwindSafe(|| {
            if !is_client() {
                return ret;
            }
            let entity = peek::<u32>(r.rcx as usize);
            let answer = unloaded_grace_answer(true, true, grace_block_of(entity), loaded_blocks_cached().as_deref(), ret);
            if answer != ret {
                unloaded_line(entity);
            }
            answer
        }))
        .unwrap_or(ret);
    }
    // Spec 2026-12-07b/04 item 1 (`hook_timing`): this hook's own part, timed until it returns.
    let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::GraceUsable);
    let _ = catch_unwind(AssertUnwindSafe(|| log_grace("grace usable", r, ret)));
    ret as usize
}

fn log_grace_level(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    // Spec 2026-12-07b/04 item 1 (`hook_timing`): this hook's own part, timed until it returns.
    let _timer = crate::net_watch::HookTimer::start(crate::net_watch::HookSlot::OtherCondition);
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
    let look = ori_fn(r.rcx, r.rdx, r.r8, r.r9);
    // The look line only (build 22: no rewrite; docs/plans/2026-12-06/08-npc-ghost-look.md).
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let base = IMAGE_BASE.load(Ordering::Relaxed);
        if base == 0 || chr < 0x10000 || !any_session() {
            return;
        }
        npc_look_log(base, chr, look as u32 as i32)
    }));
    look as usize
}

/// The NpcParam row's wander-ghost fields of a character, for the look line: (wanderGhostPhantomId +0x240,
/// isChangeWanderGhost +0x149 bit 7, ghostModelId +0x110). Read through the character's vtable +0x178 holder, the
/// same call the look choice makes in this hook's context (landmark [`WANDER_LOOK_ROW_PROLOGUE`]). None when the
/// landmark differed, the vtable or its slot is not in the game image, or the holder or row is null.
fn wander_fields(base: usize, chr: usize) -> Option<(i32, bool, i16)> {
    if !WANDER_ROW_OK.load(Ordering::Relaxed) || chr < 0x10000 {
        return None;
    }
    let size = crate::net_watch::image_size(base);
    let in_image = |a: usize| size != 0 && a >= base && a < base + size;
    let vtable = peek::<usize>(chr);
    if !in_image(vtable) {
        return None;
    }
    let get = peek::<usize>(vtable + 0x178);
    if !in_image(get) {
        return None;
    }
    // SAFETY: the character's own virtual at slot +0x178 (game code, checked in the image), called with the
    // character as `0x1403F0C20` calls it (`0x1403F0C6F`): it returns the holder of the character's param row.
    let holder = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize) -> usize>(get)(chr) };
    let row = peek::<usize>(holder);
    if row < 0x10000 {
        return None;
    }
    Some((peek::<i32>(row + 0x240), peek::<u8>(row + 0x149) & 0x80 != 0, peek::<i16>(row + 0x110)))
}

/// 5b. **Wander ghosts on a guest (build 22, docs/plans/2026-12-06/08-npc-ghost-look.md; owner: "Merchant Kale and
///     Princess Ranni look like ghosts to the guest").** The creation-time visitor test `0x140509C30` (21 bytes: it
///     calls `0x14067B5D0`, which returns `[GameMan]+0xD90` and ignores rcx, and jumps to `0x1409FA6D0`) is true when
///     the session manager's lobby word +0xC reads 6 (this game is a Client), or the pseudo-multiplayer state's +0x178
///     is not 0 (a ceremony made this game an NPC host), or `0x14067B2B0` (always false). Its two callers, the
///     character constructor (`0x1404CF2E1` in `0x1404CEF50`) and a creation-data path (`0x140404DC3` in
///     `0x140404CA0`), turn an NpcParam row with wanderGhostPhantomId (+0x240 > -1) or the change bit (+0x149 bit 7)
///     into chr type 4 when it is true: the team code `0x1403F7840` gives type 4 the fixed team 5, and the look choice
///     `0x1403F0C20` the row's +0x240 as its PhantomParam look (900). The host (lobby 3) makes the same NPCs type 5,
///     team 26, no look. Live switch `npc_plain_look`: in a session (lobby word 6) with no ceremony (+0x178 == 0) a
///     "yes" becomes "no"; everything else is the game's answer. Raw reads exactly as the original reads them
///     (creation runs in load jobs too: no `sdk::with_instance`, no `any_session()`); a null pointer changes nothing.
const WANDER_GHOST_TEST_OFFSET: usize = 0x1_4050_9c30 - 0x1_4000_0000;
/// The whole function (its relative call and jump are among the bytes the hook library moves; the executable is
/// hash-admitted and the bytes are compared exactly, as for `STORY_DISTANCE_TEST_PROLOGUE`).
const WANDER_GHOST_TEST_PROLOGUE: [u8; 21] = [
    0x48, 0x83, 0xEC, 0x28, 0xE8, 0x97, 0x19, 0x17, 0x00, 0x48, 0x8B, 0xC8, 0x48, 0x83, 0xC4, 0x28, 0xE9, 0x8B, 0x0A, 0x4F, 0x00,
];
/// Landmark: the constructor's call of the test, then `test al, al; je`.
const WANDER_GHOST_CTOR_CALL_OFFSET: usize = 0x1_404c_f2e1 - 0x1_4000_0000;
const WANDER_GHOST_CTOR_CALL_PROLOGUE: [u8; 9] = [0xE8, 0x4A, 0xA9, 0x03, 0x00, 0x84, 0xC0, 0x74, 0x57];
/// Landmark: the creation-data path's call of the test, then `test al, al; je`.
const WANDER_GHOST_DATA_CALL_OFFSET: usize = 0x1_4040_4dc3 - 0x1_4000_0000;
const WANDER_GHOST_DATA_CALL_PROLOGUE: [u8; 9] = [0xE8, 0x68, 0x4E, 0x10, 0x00, 0x84, 0xC0, 0x74, 0x4E];
/// Landmark: the shared test's third term, which always answers false.
const WANDER_GHOST_FALSE_OFFSET: usize = 0x1_4067_b2b0 - 0x1_4000_0000;
const WANDER_GHOST_FALSE_PROLOGUE: [u8; 3] = [0x32, 0xC0, 0xC3];
/// Landmark: the getter the test calls, `[GameMan]+0xD90` (the GameMan pointer at `0x143D709A8`, rip-relative).
const WANDER_GHOST_PMI_GET_OFFSET: usize = 0x1_4067_b5d0 - 0x1_4000_0000;
const WANDER_GHOST_PMI_GET_PROLOGUE: [u8; 15] = [0x48, 0x8B, 0x05, 0xD1, 0x53, 0x6F, 0x03, 0x48, 0x8B, 0x80, 0x90, 0x0D, 0x00, 0x00, 0xC3];
/// Landmark: the shared test's terms (`0x1409FA710`): the lobby word `[[0x143D81560]+0xC]`, the ceremony word
/// `[pmi+0x178]`, the always-false call, then "6 -> true", "not 0 -> true", "the call -> true".
const WANDER_GHOST_TERMS_OFFSET: usize = 0x1_409f_a710 - 0x1_4000_0000;
const WANDER_GHOST_TERMS_PROLOGUE: [u8; 34] = [
    0x48, 0x8B, 0x05, 0x49, 0x6E, 0x38, 0x03, 0x8B, 0x58, 0x0C, 0x8B, 0xBF, 0x78, 0x01, 0x00, 0x00, 0xE8, 0x8B, 0x0B, 0xC8,
    0xFF, 0x83, 0xFB, 0x06, 0x74, 0x13, 0x85, 0xFF, 0x75, 0x0F, 0x84, 0xC0, 0x75, 0x0B,
];
/// Landmark for the look line's wander fields: the look choice's call of the character's vtable +0x178 (the param
/// row's holder), the row pointer read from it, and its compare of the row's +0x240 for chr type 4 (`0x1403F0C5F`).
const WANDER_LOOK_ROW_OFFSET: usize = 0x1_403f_0c5f - 0x1_4000_0000;
const WANDER_LOOK_ROW_PROLOGUE: [u8; 72] = [
    0x48, 0x8B, 0x07, 0x48, 0x8B, 0xCF, 0x48, 0x89, 0x6C, 0x24, 0x68, 0x48, 0x89, 0x74, 0x24, 0x70, 0xFF, 0x90, 0x78, 0x01,
    0x00, 0x00, 0x48, 0x8B, 0xF0, 0x48, 0x85, 0xC0, 0x74, 0x31, 0x48, 0x8B, 0x28, 0x48, 0x85, 0xED, 0x74, 0x29, 0xBB, 0x01,
    0x00, 0x00, 0x00, 0x48, 0x8D, 0x54, 0x24, 0x60, 0x48, 0x8B, 0xCF, 0x89, 0x5C, 0x24, 0x20, 0xE8, 0xA5, 0xE1, 0xFF, 0xFF,
    0x83, 0x38, 0x04, 0x75, 0x0E, 0x83, 0xBD, 0x40, 0x02, 0x00, 0x00, 0xFF,
];
/// Landmark for the masked-answer line (log only): the constructor looks the character's NpcParam row up by the
/// creation data's +0x4C (r15) and keeps its holder at `[chr+0x598]` (rdi) (`0x1404CF014`).
const WANDER_CTOR_ID_OFFSET: usize = 0x1_404c_f014 - 0x1_4000_0000;
const WANDER_CTOR_ID_PROLOGUE: [u8; 34] = [
    0x41, 0x8B, 0x57, 0x4C, 0x4C, 0x89, 0x30, 0x89, 0x70, 0x08, 0x44, 0x89, 0x70, 0x0C, 0x48, 0x8B, 0xC8, 0xE8, 0x16, 0x54,
    0x87, 0x00, 0xEB, 0x03, 0x49, 0x8B, 0xDE, 0x48, 0x89, 0x9F, 0x98, 0x05, 0x00, 0x00,
];
/// Landmark for the masked-answer line (log only): after a true answer the constructor reads the row from
/// `[[chr+0x598]]` and tests its +0x240 against -1 and its +0x149 against 0x80 (`0x1404CF2EA`).
const WANDER_CTOR_ROW_OFFSET: usize = 0x1_404c_f2ea - 0x1_4000_0000;
const WANDER_CTOR_ROW_PROLOGUE: [u8; 49] = [
    0x4C, 0x8B, 0xB7, 0x98, 0x05, 0x00, 0x00, 0x49, 0x8B, 0x06, 0x48, 0x85, 0xC0, 0x74, 0x48, 0x83, 0xB8, 0x40, 0x02, 0x00,
    0x00, 0xFF, 0x7E, 0x0D, 0x48, 0x8D, 0x4D, 0xA0, 0xE8, 0xE5, 0x56, 0xF3, 0xFF, 0x8B, 0x18, 0xEB, 0x32, 0x48, 0x85, 0xC0,
    0x74, 0x2D, 0x80, 0xB8, 0x49, 0x01, 0x00, 0x00, 0x80,
];
/// Landmark for the masked-answer line (log only): after a true answer the creation-data path looks its row up
/// (the constructor's lookup `0x140D44440`) by `[[r14+0x68]+0xC]` (`0x140404DCC`); the row itself comes only after.
const WANDER_DATA_ID_OFFSET: usize = 0x1_4040_4dcc - 0x1_4000_0000;
const WANDER_DATA_ID_PROLOGUE: [u8; 34] = [
    0x49, 0x8B, 0x46, 0x68, 0x8B, 0x50, 0x0C, 0x48, 0x89, 0x5C, 0x24, 0x58, 0xC7, 0x44, 0x24, 0x60, 0xFF, 0xFF, 0xFF, 0xFF,
    0x89, 0x5C, 0x24, 0x64, 0x48, 0x8D, 0x4C, 0x24, 0x58, 0xE8, 0x52, 0xF6, 0x93, 0x00,
];
const WANDER_SESSION_MAN_OFFSET: usize = 0x1_43d8_1560 - 0x1_4000_0000;
/// The look line's wander fields may be read ([`WANDER_LOOK_ROW_PROLOGUE`] matched at install).
static WANDER_ROW_OK: AtomicBool = AtomicBool::new(false);
/// The masked-answer line may read the callers' registers ([`WANDER_CTOR_ID_PROLOGUE`],
/// [`WANDER_CTOR_ROW_PROLOGUE`] and [`WANDER_DATA_ID_PROLOGUE`] matched at install).
static WANDER_CALLERS_OK: AtomicBool = AtomicBool::new(false);
/// Masked answers so far (every thread: creation runs in load jobs too), every kind.
static WANDER_MASKED: AtomicU32 = AtomicU32::new(0);
/// Masked answers for a wander-ghost row (the ones that change a character), and for a row not read.
static WANDER_SOLID: AtomicU32 = AtomicU32::new(0);
static WANDER_UNREAD: AtomicU32 = AtomicU32::new(0);

/// The masked answer's character, read where its caller holds it (log only): (NpcParam id, the row's (+0x240,
/// +0x149)). The constructor (rdi = the character, r15 = its creation data) has the row before the test; the
/// creation-data path (r14) has only the id it looks the row up by afterwards; any other caller: nothing.
fn wander_caller_row(r: &Registers, caller: usize) -> (Option<i32>, Option<(i32, u8)>) {
    use unseamless_core::npc_look::{CALLER_CONSTRUCTOR, CALLER_CREATION_DATA};
    if !WANDER_CALLERS_OK.load(Ordering::Relaxed) {
        return (None, None);
    }
    // The reads below are the ones the caller itself makes around this call (its landmarks above), so they hold
    // whatever it holds; callee-saved rdi / r14 / r15 reach the hook unchanged.
    match caller {
        CALLER_CONSTRUCTOR => {
            let data = r.r15 as usize;
            let id = (data >= 0x10000).then(|| peek::<i32>(data + 0x4c));
            let chr = r.rdi as usize;
            let holder = if chr >= 0x10000 { peek::<usize>(chr + 0x598) } else { 0 };
            let row = if holder >= 0x10000 { peek::<usize>(holder) } else { 0 };
            (id, (row >= 0x10000).then(|| (peek::<i32>(row + 0x240), peek::<u8>(row + 0x149))))
        }
        CALLER_CREATION_DATA => {
            let owner = r.r14 as usize;
            let data = if owner >= 0x10000 { peek::<usize>(owner + 0x68) } else { 0 };
            ((data >= 0x10000).then(|| peek::<i32>(data + 0xc)), None)
        }
        _ => (None, None),
    }
}

/// Hook the wander-ghost test once its bytes and its landmarks read as expected; any difference: one warn line, no
/// hook (NPCs as the game makes them).
fn install_wander_ghost(base: usize) {
    let reads = |off: usize, bytes: &[u8]| code_reads(base + off, bytes);
    WANDER_ROW_OK.store(reads(WANDER_LOOK_ROW_OFFSET, &WANDER_LOOK_ROW_PROLOGUE), Ordering::Relaxed);
    WANDER_CALLERS_OK.store(
        reads(WANDER_CTOR_ID_OFFSET, &WANDER_CTOR_ID_PROLOGUE)
            && reads(WANDER_CTOR_ROW_OFFSET, &WANDER_CTOR_ROW_PROLOGUE)
            && reads(WANDER_DATA_ID_OFFSET, &WANDER_DATA_ID_PROLOGUE),
        Ordering::Relaxed,
    );
    let checks: [(usize, &[u8]); 6] = [
        (WANDER_GHOST_TEST_OFFSET, &WANDER_GHOST_TEST_PROLOGUE),
        (WANDER_GHOST_CTOR_CALL_OFFSET, &WANDER_GHOST_CTOR_CALL_PROLOGUE),
        (WANDER_GHOST_DATA_CALL_OFFSET, &WANDER_GHOST_DATA_CALL_PROLOGUE),
        (WANDER_GHOST_FALSE_OFFSET, &WANDER_GHOST_FALSE_PROLOGUE),
        (WANDER_GHOST_PMI_GET_OFFSET, &WANDER_GHOST_PMI_GET_PROLOGUE),
        (WANDER_GHOST_TERMS_OFFSET, &WANDER_GHOST_TERMS_PROLOGUE),
    ];
    if let Some((off, _)) = checks.iter().find(|(off, bytes)| !reads(*off, bytes)) {
        log::warn!("solo_rules: the wander-ghost test or its callers differ at {off:#x} \u{2014} not hooked (NPCs as the game makes them)");
        return;
    }
    install_retn("wander-ghost test", base + WANDER_GHOST_TEST_OFFSET, &WANDER_GHOST_TEST_PROLOGUE, gate_wander_ghost);
}

/// The wander-ghost test (live switch `npc_plain_look`): the original always runs (it has no side effects); a true
/// answer becomes false in a session with no NPC-host ceremony ([`unseamless_core::npc_look::wander_ghost_answer`]).
fn gate_wander_ghost(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    if ret & 0xff == 0 {
        return ret as usize;
    }
    let masked = catch_unwind(AssertUnwindSafe(|| {
        let on = live(Live::NpcPlainLook);
        let base = IMAGE_BASE.load(Ordering::Relaxed);
        if !on || base == 0 {
            return false;
        }
        // The words the original just read, read the same way: the session manager's lobby word, the
        // pseudo-multiplayer state's NPC-host word. A null pointer on the way: None (the game's answer).
        let sm = peek::<usize>(base + WANDER_SESSION_MAN_OFFSET);
        let lobby = (sm >= 0x10000).then(|| peek::<u32>(sm + 0xC));
        let gm = peek::<usize>(base + GAME_MAN_OFFSET);
        let pmi = if gm >= 0x10000 { peek::<usize>(gm + 0xD90) } else { 0 };
        let npc_host = (pmi >= 0x10000).then(|| peek::<u32>(pmi + 0x178));
        if unseamless_core::npc_look::wander_ghost_answer(true, on, lobby, npc_host) {
            return false;
        }
        use unseamless_core::npc_look::{LOG_FIRST, Masked, caller_name, log_masked, masked_kind};
        let all = WANDER_MASKED.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(base) } else { 0 };
        let (id, row) = wander_caller_row(r, caller);
        // The test runs for every character of the constructor's type 5 before its row is looked at: an ordinary
        // row (enemies, most NPCs) is only counted, so the first lines name the characters the answer changes.
        let kind = masked_kind(row);
        let n = match kind {
            Masked::Plain => return true,
            Masked::Wander => WANDER_SOLID.fetch_add(1, Ordering::Relaxed).wrapping_add(1),
            Masked::Unread => WANDER_UNREAD.fetch_add(1, Ordering::Relaxed).wrapping_add(1),
        };
        if log_masked(n) {
            let more = if n == LOG_FIRST { "; further ones of this kind every 1000th" } else { "" };
            let id = id.map_or_else(|| "?".to_string(), |v| v.to_string());
            match row {
                Some((phantom, change)) => log::info!(
                    "solo_rules: an NPC created as a visitor's wander ghost is made solid here (#{n}, caller {caller:#x} {}, NpcParam {id}, wander ghost {phantom} change {}; {all} visitor answers dropped in all){more}",
                    caller_name(caller),
                    u8::from(change >= 0x80)
                ),
                None => log::info!(
                    "solo_rules: a visitor answer is dropped for a character whose row is not read here (#{n}, caller {caller:#x} {}, NpcParam {id}: a wander ghost made solid only if its row has a ghost id; {all} visitor answers dropped in all){more}",
                    caller_name(caller)
                ),
            }
        }
        true
    }))
    .unwrap_or(false);
    if masked { 0 } else { ret as usize }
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
    if crate::patch::write_refused(addr, 1).is_some() {
        return false;
    }
    let before = crate::patch::live_code::<1>(addr);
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
    // The toggled byte joins the record of the mod's own writes (once: a toggle back records nothing new).
    crate::patch::record_write("solo_rules: the talk scripts' client check", crate::patch::WriteKind::Patch, addr, &before, &[value]);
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
    if !ARMED.load(Ordering::Relaxed) {
        return;
    }
    let _ = catch_unwind(ask_owners);
    let _ = catch_unwind(role_after_load);
    // Talk scripts: a white phantom is not "a client" while in a session. Every frame (one byte read): the
    // 2026-12-02 two-PC guest reached Ingame 0.14 s before the half-second tick switched the check off, its
    // grace script read "client" at that moment and kept it (no rest prompt for the whole session).
    let _ = catch_unwind(|| {
        let session = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
        let in_session = matches!(session, Some(LobbyState::Host | LobbyState::Client));
        let je = TALK_JE.load(Ordering::Relaxed);
        if je != 0 {
            let want = if in_session { 0xEB } else { 0x74 };
            if peek::<u8>(je) != want && write_code_byte(je, want) {
                log::info!("solo_rules: talk scripts' client check {}", if in_session { "off (session)" } else { "back on" });
            }
        }
    });
    let _ = catch_unwind(crate::solo_feel::tick);
    // Event 950's verdict lines (live switch `melina_watch`): written here, outside the game's script tests.
    let _ = catch_unwind(story_rest_tick);
    // Spec 2026-12-28/07 (`guest_rest_story`): the client load's line, Melina's counter.
    let _ = catch_unwind(rest_story_tick);
    // Spec 2026-12-28/08 (`rest_lock_guard`): the rest scene's lock and the stored scene wait keep an owner.
    crate::rest_lock::tick();
    let _ = catch_unwind(crate::guest_body::tick);
    // The grace probe after an in-place leave or an own-world load (live switch `leave_watch`; only while armed).
    let _ = catch_unwind(crate::leave_watch::tick);
    if !TICKS.fetch_add(1, Ordering::Relaxed).is_multiple_of(30) {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let base = IMAGE_BASE.load(Ordering::Relaxed);
        let session = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state);
        let in_session = matches!(session, Some(LobbyState::Host | LobbyState::Client));
        // The rest's respawn wait: shortened at the wait step itself (gate_rest_wait); back to vanilla once
        // the session is over.
        let ctrl = peek::<usize>(peek::<usize>(base + EVENT_MAN_OFFSET) + 0xc0);
        if !in_session && ctrl >= 0x10000 && REST_WAIT_CHANGED.swap(false, Ordering::Relaxed) {
            // SAFETY: the live CSEventWorldAreaTimeCtrl's f32 timeout (read by its wait step 0x1406102B0).
            unsafe { ((ctrl + 0xf8) as *mut f32).write_volatile(REST_WAIT_VANILLA) };
            log::info!("solo_rules: rest respawn wait back to {REST_WAIT_VANILLA} s");
        }
        // Torrent's whistle.
        whistle_for_session(in_session);
        // The grace repairs' read-back (spec 2026-12-05/05 item 3).
        grace_readback(in_session);
        // Live switches (the text file next to the logs).
        live_poll();
        // World resets shared through the side channel.
        world_resets(base, session);
        // The host's death respawn reset its world: its guests follow (risk P10).
        host_death_resets(session);
        // Remote players held inactive (off unless switched on).
        if in_session && live(Live::ForcePlayersActive) {
            force_players_active();
        }
        // Block owners: the host repeats its owner table to each guest; both log the table's size.
        block_owners(base, session);
        // Spec 2026-12-28/11: the entries nobody needs any more go; the maps only a guest has are said.
        let _ = catch_unwind(|| crate::guest_alone::tick(base, session));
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
pub(crate) fn in_session() -> bool {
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
///     `0x140C96A20` again for a guest the moment that guest finished loading into its world (the guest
///     asks over the side channel, `Progress` 17), and for every guest when it claims new blocks (run
///     34+; before, it repeated the table ~25 s and ~45 s after a guest appeared). Both games log the
///     owner map's size on change.
const SEND_OWNERS_OFFSET: usize = 0x1_40c9_6a20 - 0x1_4000_0000;
const SEND_OWNERS_PROLOGUE: [u8; 12] = [0x40, 0x55, 0x56, 0x57, 0x48, 0x83, 0xEC, 0x50, 0x48, 0xC7, 0x44, 0x24];
/// The owner map's (size, own) when the host last claimed (claims run when it changes).
static OWNERS_CLAIMED_AT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);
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
    if lobby != Some(LobbyState::Host) {
        return;
    }
    // Ninth run: claiming with the Steam id while the game's own id read 0 (offline) made the host lose
    // its NPC, boss and grace; tenth run (no claim): the guest loaded none of them. With the own-id hook
    // (21) the game's own id is the Steam id in a session, so the claim is consistent. Claimed only when
    // the owner map changed (a block loaded or unloaded); new claims go to every guest at once.
    if OWNERS_CLAIMED_AT.swap(packed, Ordering::Relaxed) == packed {
        return;
    }
    if live(Live::ClaimBlocks) && claim_own_blocks(base, mom, own, owners) {
        for id in guests {
            send_owners(base, mom, id, "the host claimed new blocks");
        }
    }
}

/// The host's owner table to one guest (`0x140C96A20(MOM, &steam_id)`, what AddMember calls).
fn send_owners(base: usize, mom: usize, steam_id: u64, why: &str) {
    if !live(Live::ResendOwners) {
        return;
    }
    let send = base + SEND_OWNERS_OFFSET;
    if !code_reads(send, &SEND_OWNERS_PROLOGUE) {
        log::warn!("solo_rules: the owner-table send moved; not sent");
        return;
    }
    // SAFETY: byte-checked entry; the call AddMember makes (rcx = the session's block-owner manager,
    // rdx = the member's SteamID64), on the game thread.
    unsafe {
        std::mem::transmute::<usize, extern "win64" fn(usize, *const u64)>(send)(mom, &steam_id);
    }
    log::info!("solo_rules: sent the block-owner table to a guest ({why})");
}

/// `Progress` kind: a guest finished loading into the host's world and asks for the owner table (it can
/// read it only then: packet 0x36 is read in lobby 6, and its reload clears what it had).
pub const KIND_OWNERS_PLEASE: u8 = 17;
static OWNERS_ASKED_LOAD: AtomicU32 = AtomicU32::new(0);

static ROLE_LOAD: AtomicU32 = AtomicU32::new(0);

/// Per frame: the joiner's multiplay role, set again at the moment its reload (which resets it) is done.
fn role_after_load() {
    let load = crate::world_load::seq();
    if ROLE_LOAD.load(Ordering::Relaxed) == load {
        return;
    }
    ROLE_LOAD.store(load, Ordering::Relaxed);
    let client = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state == LobbyState::Client)
        .unwrap_or(false);
    if !client {
        return;
    }
    let base = IMAGE_BASE.load(Ordering::Relaxed);
    let pgd = peek::<usize>(peek::<usize>(base + GAME_DATA_MAN_OFFSET) + 8);
    if pgd >= 0x10000 && peek::<u8>(pgd + 0xe5) == 0 {
        // SAFETY: our own live PlayerGameData; +0xE5 is its one-byte multiplay role.
        unsafe { ((pgd + 0xe5) as *mut u8).write_volatile(1) };
        log::info!("solo_rules: multiplay role 0 -> 1 (WhiteSummon) after the reload reset it");
    }
}

/// Per frame: a guest asks for the owner table the moment it finished loading into the host's world.
fn ask_owners() {
    let load = crate::world_load::seq();
    if OWNERS_ASKED_LOAD.load(Ordering::Relaxed) == load {
        return;
    }
    let (client, ingame) = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        (
            crate::session::read(s).lobby_state == LobbyState::Client,
            peek::<u32>(s as *const CSSessionManager as usize + 0x10) == 6,
        )
    })
    .unwrap_or((false, false));
    // A guest whose load finished a moment before its session reached "in game" asks once it has.
    if client && !ingame {
        return;
    }
    OWNERS_ASKED_LOAD.store(load, Ordering::Relaxed);
    if client && live(Live::ResendOwners) {
        log::info!("solo_rules: the guest finished loading — asking the host for its block-owner table");
        crate::progress::report(KIND_OWNERS_PLEASE, 0, crate::flag_sync::own_name());
    }
}

/// (blocks in the owner map, blocks whose owner is 0).
fn owner_gaps(pairs: &[(u32, u64)]) -> (usize, usize) {
    (pairs.len(), pairs.iter().filter(|(_, owner)| *owner == 0).count())
}

/// Whether a guest's instant join has to ask for the table.
fn join_must_ask(known: usize, without_owner: usize) -> bool {
    known == 0 || without_owner > 0
}

/// From instant_join, when this guest's in-place join is done (game thread, once per instant join). An instant
/// join runs no load, so [`ask_owners`] (which asks when the load count changes) never asks for it. Build 16's
/// guest read the host's table (packet 0x36) just before its instant join; if that table is ever missed, the
/// guest would know no owner and the host's map characters would stay inactive until the host's next claim. So the
/// guest asks here, but only when the table is missing or has blocks without an owner (id 1: the host logs the
/// other reason). Live switch `ask_owners_at_join`. No game function is called here.
pub(crate) fn owners_after_instant_join() {
    if !live(Live::AskOwnersAtJoin) || !live(Live::ResendOwners) || !is_client() {
        return;
    }
    let mom = crate::sdk::with_instance::<CSSessionManager, _>(|s| peek::<usize>(s as *const CSSessionManager as usize + 0x30))
        .unwrap_or(0);
    if mom < 0x10000 {
        log::info!("solo_rules: the instant join is done — no block-owner manager; not asking");
        return;
    }
    let (known, without_owner) = owner_gaps(&owner_pairs(mom + 0x8));
    let own = peek::<u32>(mom + 0x28);
    let ask = join_must_ask(known, without_owner);
    log::info!(
        "solo_rules: the instant join is done — block owners known {known} ({without_owner} with no owner), own blocks {own}: {}",
        if ask { "asking the host for its block-owner table" } else { "the host's table is here, not asking" }
    );
    if ask {
        crate::progress::report(KIND_OWNERS_PLEASE, 1, crate::flag_sync::own_name());
    }
}

/// From flag_sync's receiver (the host): a guest asked for the owner table (`id` 1: at its instant join, when its
/// own table was missing or had gaps; anything else, and every older build: after its load).
pub fn owners_requested(from: u64, id: u32) {
    let base = IMAGE_BASE.load(Ordering::Relaxed);
    let host = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        (crate::session::read(s).lobby_state == LobbyState::Host).then(|| peek::<usize>(s as *const CSSessionManager as usize + 0x30))
    })
    .flatten();
    if let Some(mom) = host.filter(|m| *m >= 0x10000) {
        let why = if id == 1 { "the guest's instant join found no usable owner table" } else { "the guest finished loading" };
        send_owners(base, mom, from, why);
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
pub(crate) fn owner_pairs(map_head_ptr: usize) -> Vec<(u32, u64)> {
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
///
/// Review of spec 07 (PORT item 149): this check runs after `install` hooked the same entry (`gate_local_id`), so in
/// build 24 it always read our own hook's jump and returned 0 (the claim used the Steam id). It reads the live bytes on
/// purpose (`patch::live_code`, not the overlay of `code_reads`), so build 24's behaviour is kept: the getter is called
/// only when our hook is not on it, and never from here through our own hook.
fn local_session_id(base: usize) -> u64 {
    let getter = base + LOCAL_ID_OFFSET;
    let holder = peek::<usize>(base + LOCAL_ID_HOLDER_OFFSET);
    if holder < 0x10000 || crate::patch::live_code::<10>(getter) != LOCAL_ID_PROLOGUE {
        return 0;
    }
    let mut out = 0u64;
    // SAFETY: byte-checked getter (`rcx` = the holder, `rdx` = an 8-byte out slot, returns rdx).
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, *mut u64) -> *mut u64>(getter)(holder, &mut out) };
    out
}

/// The id the owner map holds for this game's own blocks.
pub(crate) fn host_owner_id(base: usize) -> Option<u64> {
    match local_session_id(base) {
        0 => crate::steam::self_steam_id(),
        id => Some(id),
    }
}

/// Host: put every block of the owner map into the own set with this game's id. Returns whether it
/// claimed any.
fn claim_own_blocks(base: usize, mom: usize, own: u32, owners: u32) -> bool {
    if owners == 0 || own >= owners {
        return false;
    }
    // Eighth run: this returned early with no log (the game's own id read 0, or the entry moved).
    let game_id = local_session_id(base);
    let local = host_owner_id(base).unwrap_or(0);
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
/// ~3 s alone (at ~2 ticks a second) ends the host's session, or (live switch `host_keeps_session`) is noted once.
const ALONE_TICKS_TO_LEAVE: u32 = 6;

/// 9. **The host after its last guest left.** The go-home skip (3) keeps the host in its world, but its
///    session stayed open with nobody in it ("stuck in multiplayer": no grace, no Quit). Once a guest has
///    been in the session and the host has been alone ~3 s, the host leaves the session the same way the
///    leave key does (the session ends; a new one is a new join).
///
///    2026-12-04 (docs/plans/2026-12-04/01-session-reopen-and-items.md): with the live switches
///    `host_keeps_session` and `session_repeat` on and stay_connected armed, the host keeps its session
///    instead (11 host logs of 12-01 show Host 2 -> 1 -> 2 players in one session): the same guest walks
///    back in without a new create. Said once per guest: `HAD_GUEST` is set again only by the next one.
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
        HAD_GUEST.store(false, Ordering::Relaxed);
        if live(Live::HostKeepsSession) && live(Live::SessionRepeat) && crate::stay_connected::armed() {
            log::info!("solo_rules: the host is alone since its guest left — its world stays open (session kept)");
        } else {
            log::info!("solo_rules: the host has been alone since its guest left — ending the session");
            crate::features::session_actions::leave_session_now("host alone");
        }
    }
}

/// Whether the local player is alive (`None` = no active player).
pub(crate) fn player_alive() -> Option<bool> {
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
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149).
    crate::patch::code_matches(site, expected)
}

/// For a dead guest in an Ingame session: switch to the stay-in-session reload (see 12). Returns
/// whether it did. 2026-12-07b (`death_restart_runs`): a death restart counts as dead whatever the HP reads (a guest's
/// HP-floor death would otherwise take the session-leaving go-home); HP 0 still counts as before.
fn dead_guest_stays(death_restart: bool) -> bool {
    let base = IMAGE_BASE.load(Ordering::Relaxed);
    let Some(manager) = crate::sdk::with_instance::<CSSessionManager, _>(|s| s as *const CSSessionManager as usize)
    else {
        return false;
    };
    // Lobby Client (6) and protocol Ingame (6), the local player dead.
    if base == 0
        || peek::<u32>(manager + 0xc) != 6
        || peek::<u32>(manager + 0x10) != 6
        || !(death_restart || player_alive() == Some(false))
    {
        return false;
    }
    let (set_reentry, send_warping) = (base + SET_REENTRY_OFFSET, base + SEND_WARPING_OFFSET);
    if !code_reads(set_reentry, &SET_REENTRY_PROLOGUE) || !code_reads(send_warping, &SEND_WARPING_PROLOGUE) {
        log::warn!("solo_rules: the stay-in-session reload's functions moved; the guest's death goes home");
        return false;
    }
    // docs/plans/2026-12-07c/05 (decision 2, `wipe_reset_first`): a guest that owes a wipe clears the fight's temp map
    // flags before its reload (the store is kept through the protocol-7 reload: research 1), so its scripts do not show
    // the bar again; boss_rules checks them at the load end. Review (findings 9, 11): only a wipe the host's notice
    // confirmed (a guest death while the host lives clears nothing, decision 5).
    if live(Live::WipeResetFirst) {
        if let Some(owed) = crate::boss_rules::wipe_to_act_on() {
            let _ = catch_unwind(AssertUnwindSafe(|| crate::flag_sync::wipe_reset(&owed.blocks)));
        } else if let Some(owed) = crate::boss_rules::wipe_owed() {
            log::info!(
                "flag_sync: wipe reset before the reload - not done ({}: not confirmed by the host's notice yet; checked again at the load end)",
                owed.why.text()
            );
        }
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
    // The scripts that run after this reload draw again: draw_watch logs their instructions anew.
    crate::draw_watch::new_generation("the guest died and reloads in the host's world");
    true
}

/// 2026-12-07b (PORT item 122): each charted death site (unseamless_core::death_restart::DEATH_SITE_RVAS) must read as an
/// `E8` call of the go-home wrapper, and its function's entry as charted; otherwise that site is not used (one warn line
/// naming what failed) and the own-death signal still tells a death restart there. Review of spec 03: called from
/// `install` before any hook goes in (boss_rules' "death step (guest)" hook sits on `0x1405A9330`'s entry), and each
/// site keeps its own flag (one failure never turns off the host's death kick).
fn check_death_sites(base: usize) {
    use unseamless_core::death_restart::{DEATH_SITE_FN_RVAS, DEATH_SITE_RVAS, site_calls_go_home, site_check_failure};
    let entries = [(DEATH_KICK_OFFSET, &DEATH_KICK_PROLOGUE), (PHANTOM_GO_HOME_OFFSET, &PHANTOM_GO_HOME_PROLOGUE)];
    for (i, ret) in DEATH_SITE_RVAS.iter().enumerate() {
        let (entry, prologue) = entries[i];
        let at = base + ret - 5;
        // The game's five bytes there, read through every hook and patch this mod placed (spec 07, PORT item 149).
        let code = crate::patch::code_bytes::<5>(at);
        let (op, rel) = (code[0], i32::from_le_bytes([code[1], code[2], code[3], code[4]]));
        let call = site_calls_go_home(op, base + ret, rel, base + GO_HOME_OFFSET);
        let entry_ok = entry == DEATH_SITE_FN_RVAS[i] && code_reads(base + entry, prologue);
        let failure = site_check_failure(call, entry_ok);
        DEATH_SITES_OK[i].store(failure.is_none(), Ordering::Relaxed);
        match failure {
            None => log::info!("solo_rules: the death site at {ret:#x} reads as a call of the go-home wrapper inside {entry:#x}"),
            Some("call") => {
                log::warn!(
                    "solo_rules: the death sites read {code:02x?} at {ret:#x}, expected a call of the go-home wrapper — only the own-death signal is used there"
                );
            }
            Some(_) => log::warn!(
                "solo_rules: the death site at {ret:#x} reads as a call of the go-home wrapper, but its function's entry at {entry:#x} does not read as charted — only the own-death signal is used there"
            ),
        }
    }
}

/// The death sites' install checks as the go-home gate reads them (one flag per site).
fn death_sites_ok() -> [bool; 2] {
    [DEATH_SITES_OK[0].load(Ordering::Relaxed), DEATH_SITES_OK[1].load(Ordering::Relaxed)]
}

/// This game's player's HP (`None` = no active player).
pub(crate) fn own_hp() -> Option<i32> {
    crate::sdk::with_active_main_player(|p| p.superclass().modules.data.hp)
}

/// The last go-home decision for boss_rules' watchdog line: its text and its caller's rva.
pub(crate) fn last_go_home() -> (&'static str, usize) {
    let text = match LAST_GO_HOME.load(Ordering::Relaxed) {
        1 => "skipped",
        2 => "ran (a death restart)",
        3 => "ran",
        _ => "none",
    };
    (text, LAST_GO_HOME_RVA.load(Ordering::Relaxed))
}

/// 2026-12-08 (spec 01): how many go-homes ran (not skipped) this session of the game, and the last one's caller rva.
pub(crate) fn go_home_runs() -> (u32, usize) {
    (GO_HOME_RUNS.load(Ordering::Relaxed), LAST_GO_HOME_RVA.load(Ordering::Relaxed))
}

/// 2026-12-08 (spec 01, the death driver's last step): the go-home wrapper called from here with the death's proxy, through
/// its hook ([`gate_go_home`]: a dead guest's stay-in-session reload, [`dead_guest_stays`], then the wrapper's own load).
/// Only with the hook in place (the wrapper's entry was byte-checked at install). Returns whether it was called.
pub(crate) fn stay_reload_from_here(proxy: usize) -> bool {
    let base = IMAGE_BASE.load(Ordering::Relaxed);
    if base == 0 || proxy < 0x10000 || !ARMED.load(Ordering::Relaxed) {
        return false;
    }
    // SAFETY: the hooked entry of the go-home wrapper `(proxy) -> bool`, on the game thread, with the death event's proxy
    // as the phantom death step passes it (0x1405A93C5).
    let f: extern "win64" fn(u64) -> u64 = unsafe { std::mem::transmute(base + GO_HOME_OFFSET) };
    let _ = f(proxy as u64);
    true
}

/// Whether a death restart's go-home ran in the current load (respawn_target's "dead" place; cross review).
pub(crate) fn death_restart_ran_this_load() -> bool {
    RESTART_RAN_LOAD.load(Ordering::Relaxed) == crate::world_load::seq().wrapping_add(1)
}

/// The go-home's caller as an image offset (the return address at the hook's entry `rsp`; 0 unknown).
fn go_home_caller_rva(rsp: u64) -> usize {
    if rsp == 0 {
        return 0;
    }
    // SAFETY: the hook's entry stack: [rsp] is the wrapper's return address.
    let caller = unsafe { (rsp as *const usize).read_volatile() };
    let base = IMAGE_BASE.load(Ordering::Relaxed);
    let base = if base != 0 { base } else { unsafe { GetModuleHandleA(PCSTR::null()) }.map(|h| h.0 as usize).unwrap_or(0) };
    caller.wrapping_sub(base)
}

/// The decision of one go-home call (docs/plans/2026-12-07b/03): skipped, or run (with whether it is a death restart's
/// warp and whether it is the host's story move). Writes the decision line.
fn go_home_decide(rva: usize, restart: bool) -> (bool, bool) {
    use unseamless_core::death_restart::{go_home_skip, run_reason};
    let armed = ARMED.load(Ordering::Relaxed);
    let session = in_session();
    let alive = player_alive() == Some(true);
    // A pseudo-multiplayer fight's own return trip (docs/PORT-2.7.2.0.md item 59): skipping it would strand the
    // player in the NPC's world. Asked only where build 22 asked it (it writes its own line).
    let pseudo = armed && session && alive && crate::pseudo_multi::go_home_runs();
    let mark = crate::boss_rules::own_death_mark_text();
    if go_home_skip(armed, session, alive, pseudo, restart) {
        LAST_GO_HOME.store(1, Ordering::Relaxed);
        LAST_GO_HOME_RVA.store(rva, Ordering::Relaxed);
        let n = SKIPPED.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 20 {
            let reason = if rva == unseamless_core::death_restart::BOSS_CLEAR_RET_RVA { "boss clear" } else { "a living player's go-home" };
            log::info!("solo_rules: skipped a go-home (#{n}, caller rva {rva:#x}) — alive and in a co-op session ({reason}; death mark {mark})");
        }
        return (true, false);
    }
    LAST_GO_HOME.store(if restart { 2 } else { 3 }, Ordering::Relaxed);
    LAST_GO_HOME_RVA.store(rva, Ordering::Relaxed);
    GO_HOME_RUNS.fetch_add(1, Ordering::Relaxed);
    if restart {
        RESTART_RAN_LOAD.store(crate::world_load::seq().wrapping_add(1), Ordering::Relaxed);
    }
    // A death restart at HP > 0 (the floor) has its own line whatever else would also have let it run (review of spec 03:
    // alone, with no lobby, test 9 row 2 expects this line, not "not in a session"); a dead player's keeps "dead" (row 5).
    if restart && alive {
        if crate::door_watch::take_line(&RESTART_LINES, 20, "solo_rules: death restart lines") {
            let signal = if unseamless_core::death_restart::is_death_site(rva, death_sites_ok()) { "site" } else { "own death" };
            log::info!(
                "solo_rules: a death restart's go-home runs (HP {}, caller rva {rva:#x}, signal {signal}, death mark {mark})",
                own_hp().map_or_else(|| "unknown".to_string(), |h| h.to_string())
            );
        }
    } else if crate::door_watch::take_line(&RUN_LINES, 20, "solo_rules: go-home lines") {
        log::info!("solo_rules: a go-home runs (caller rva {rva:#x}) — {}", run_reason(armed, session, alive, pseudo, restart));
    }
    // The host's death restart in a scripted-loss map is the story's move (owner rule 12-03; `death_move_follows`).
    let story = restart
        && live(Live::DeathMoveFollows)
        && crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state == LobbyState::Host).unwrap_or(false)
        && {
            let (map, beaten, story) = crate::boss_rules::death_move_facts();
            unseamless_core::death_restart::death_move(true, map, beaten, story) == unseamless_core::death_restart::DeathMove::HostStory
        };
    (false, story)
}

fn gate_go_home(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only); rcx is forwarded by value.
    let r = unsafe { &*regs };
    // 2026-12-07b: the caller first (a death restart is told by where it was called from, or by this player's own death
    // sequence); with `death_restart_runs` off never a restart (build 22).
    let rva = catch_unwind(|| go_home_caller_rva(r.rsp)).unwrap_or(0);
    let restart = catch_unwind(|| {
        live(Live::DeathRestartRuns)
            && unseamless_core::death_restart::death_restart(rva, death_sites_ok(), crate::boss_rules::own_death_restart())
    })
    .unwrap_or(false);
    if ARMED.load(Ordering::Relaxed) {
        let _ = catch_unwind(|| dead_guest_stays(restart));
    }
    let (skip, story) = catch_unwind(AssertUnwindSafe(|| go_home_decide(rva, restart))).unwrap_or((false, false));
    if skip {
        // The wrapper returns `setne al` of the routine's result: report success.
        return 1;
    }
    if story {
        let _ = catch_unwind(crate::follow_host::story_move_due);
    }
    // docs/plans/2026-12-07c/05 (decision 9, `wipe_reset_first`): the host's death restart after a wipe it saw sends
    // "death reset pending" to the guests before its reload (the post-load "guests reset theirs" stays).
    if restart {
        let _ = catch_unwind(send_death_reset);
    }
    // Review of spec 2026-12-05b/06: the wrapper's first bytes hold its call of the warp core, which the hook moved into
    // this trampoline, so the warp core's return address points here (the warp line names it).
    GO_HOME_TRAMPOLINE.store(ori, Ordering::Relaxed);
    // SAFETY: `ori` is ilhook's trampoline for the wrapper, which takes one argument (rcx) and returns a
    // bool in al; the extra register arguments are inert under win64.
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    // A death restart's warp is not a living player's trip (the warp core's hook reads this, on this thread).
    DEATH_WARP.store(restart, Ordering::Relaxed);
    let result = ori_fn(r.rcx, r.rdx, r.r8, r.r9) as usize;
    DEATH_WARP.store(false, Ordering::Relaxed);
    result
}

/// docs/plans/2026-12-07c/05: the host's "death reset pending" (progress kind 51, `id` = the fight's first block, `who`
/// = its blocks in hex), once per load, only after a wipe this host saw (`boss_rules::wiped_here`).
fn send_death_reset() {
    let host = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state == LobbyState::Host).unwrap_or(false);
    if !live(Live::WipeResetFirst)
        || !unseamless_core::wipe::host_sends_notice(host, in_session(), true, crate::boss_rules::wiped_here())
    {
        return;
    }
    let mark = crate::world_load::seq().wrapping_add(1);
    if NOTICE_LOAD.swap(mark, Ordering::Relaxed) == mark {
        return;
    }
    let blocks = crate::boss_rules::wipe_owed().map(|o| o.blocks).unwrap_or_default();
    crate::progress::report(
        crate::boss_rules::KIND_DEATH_RESET,
        blocks.first().copied().unwrap_or(0),
        unseamless_core::wipe::blocks_text(&blocks),
    );
    log::info!(
        "solo_rules: death reset pending sent (blocks {}; a wipe here)",
        blocks.iter().map(|b| format!("{b:#x}")).collect::<Vec<_>>().join(", ")
    );
}

/// docs/plans/2026-12-07c/05 (leave_watch's arm kinds): what the load that just ended was: a death restart's (its
/// go-home ran in the load before), a living player's travel, or another.
pub(crate) fn last_load_kind() -> crate::leave_watch::Arm {
    let load = crate::world_load::seq();
    if RESTART_RAN_LOAD.load(Ordering::Relaxed) == load {
        crate::leave_watch::Arm::DeathLoad
    } else if TRAVEL_LOAD.load(Ordering::Relaxed) == load {
        crate::leave_watch::Arm::TravelLoad
    } else {
        crate::leave_watch::Arm::Load
    }
}

/// 22. **Live switches** (fork, 2026-12-01; owner: "reopening games takes a while"). The riskier session
///     changes can be switched while the game runs: `unseamless-coop/live-switches.txt` next to the logs
///     folder holds `name = on|off` lines (written with the current values when missing) and is read
///     about every 2 s; byte patches are applied or put back, hooks check their switch each call.
#[derive(Clone, Copy)]
pub(crate) enum Live {
    NearBits,
    HostSync,
    ClaimBlocks,
    OwnIdSteam,
    GuestGraceUsable,
    GuestPlayersSolo,
    NoCoopPhantoms,
    CoopCountZero,
    ResendOwners,
    RestResets,
    ForcePlayersActive,
    FlagSync,
    HideCoopMessages,
    GuestTravel,
    FollowTravel,
    RebuildPlayers,
    StoryFlags,
    WorldFlags,
    TalkSync,
    CutsceneWatch,
    NpcItemGifts,
    NetWatch,
    PartnerFullUpdate,
    BossRules,
    BossSpectate,
    FastSync,
    PromptIcons,
    GuestLastGrace,
    GuestEndPlace,
    QuickTexWait,
    QuickWorldSync,
    QuickLodWait,
    ShowPlayers,
    RideInSession,
    FastBlockClaims,
    RemoteHorseSummon,
    ReentryReadsArrivals,
    NpcSoloLook,
    ReentryReadsAll,
    GuestInstantLighting,
    InstantJoin,
    ShortFades,
    QuickOldMapRelease,
    QuickHorseWait,
    GuestRuneDrop,
    ItemsBoth,
    GraceMap,
    SessionItems,
    QuickNetTick,
    SoloFlasks,
    CutscenesKept,
    NoDistanceLimit,
    FullRunes,
    OwnProgress,
    SoloItemsSpells,
    SpiritAshes,
    HomeKeepsState,
    GuestSoloState,
    DoorFogOwnWorld,
    PersonalFlags,
    GuestPassTime,
    PickupSaves,
    QuietKeptSession,
    SpiritSharing,
    InstantLeave,
    SpiritCleanup,
    LeaveEvents,
    OwnPickups,
    QuietItems,
    DeathHold,
    SpectateHud,
    ReloadAtHost,
    MoreDoorsOwnWorld,
    FollowHostWarps,
    FollowHostMoves,
    RespawnNearLiving,
    SpectateItems,
    QuitNoCrash,
    WorldChanges,
    StoryChoices,
    GuestGreatRunes,
    GuestItemEvents,
    GuestDrops,
    GuestSpells,
    NpcSteps,
    HandinsTogether,
    GuestInteractions,
    GraceListRepair,
    GuestBossFogFirst,
    GuestWorldDrawing,
    AskOwnersAtJoin,
    SessionRepeat,
    HostKeepsSession,
    SessionFlow,
    HeldFlags,
    NetFlagsHome,
    PickupFlags,
    MapFlagsOnly,
    ResetTempFlags,
    BuildWarning,
    LogPrivacy,
    PadGlyphs,
    PadMenuEntries,
    PadPictureProbe,
    FightNeedsBossHere,
    SpectateCameraGuard,
    DrawWatch,
    ObjactWatch,
    DoorWatch,
    WallWatch,
    ScriptWatch,
    NoMultiplayWalls,
    ResetAfterCutscene,
    EpilogBound,
    FadeRescueAlone,
    EpilogWatch,
    RecvPoolWatch,
    GuestObjacts,
    ScriptedLossEndsFight,
    SpectateAtDeathEnd,
    MelinaWatch,
    TalkOnce,
    ForwardPriority,
    RevivePlayers,
    HorseOriginProbe,
    SmoothPartner,
    SmoothPartnerMore,
    DebuffSkipScriptedLoss,
    EmaciationTenth,
    StaminaWatch,
    DebuffMessages,
    MelinaShare,
    BossTalkLocal,
    TalkNoEcho,
    BossDeathLineQuiet,
    TalkWatch,
    NpcPlainLook,
    SignWatch,
    QuickWantedReply,
    HorseSyncNudge,
    SpectateSkill,
    LeaveWatch,
    NoGraceGiftCopy,
    OsCheckBudget,
    MelinaShareGuestFirst,
    RejoinWatch,
    BossClearStays,
    UnreadGuard,
    BossClearWatch,
    DeathRestartRuns,
    DeathMoveFollows,
    HookTiming,
    VetoLeversOwnCalls,
    SendAutoRestart,
    JoinRebuild,
    HostRepair,
    LinkLifecycle,
    RejoinRetry,
    SessionDropWatch,
    IntroKeepsWorld,
    GuestFogFollow,
    BossStartAnyPlayer,
    BossTargetWatch,
    BossRetarget,
    /// Reserved (fix D not built, PORT item 129): named in the table, read by nothing.
    #[allow(dead_code)]
    GuestInBattle,
    WipeResetFirst,
    GraceGateWatch,
    HoldByPlace,
    GraceGateClear,
    AwardOneAtATime,
    ItemDialogWatch,
    MelinaMirror,
    RoundtableTrip,
    WorldMirror,
    PresenceDiff,
    ReviveWatch,
    /// Reserved (spec 2026-12-07c/09): its research stopped the fix (PORT item 134); the switch gates nothing.
    #[allow(dead_code)]
    ReviveFull,
    GuestNpcSigns,
    LogBudgets,
    OsQueryBudget,
    CombatWatch,
    FastEnemySync,
    SmoothEnemy,
    ParryClaimWatch,
    CritEveryEnemy,
    DeathGateClear,
    DeathRestartDriver,
    BossClearJoinable,
    KickReopen,
    CopyFlipWatch,
    RideEndResync,
    /// Reserved (spec 2026-12-08/03): its research stopped the re-sync (PORT item 145); spec 2026-12-09b/07 R4 found no
    /// writer of the second spot either (PORT item 176). The switch gates nothing.
    #[allow(dead_code)]
    CopyFlipRebuild,
    HorseCopyVanillaSync,
    IntroByWalker,
    IntroFarNone,
    /// Retired in build 29 (spec 2026-12-28/04, PORT item 189): the host reads the guest's copy itself. Gates nothing.
    #[allow(dead_code)]
    BossStartDistance,
    /// Reserved (spec 2026-12-08/04): research 11 stopped the far fight (PORT item 146); the switch gates nothing.
    #[allow(dead_code)]
    FarBossOnGuest,
    ParryClaims,
    SpiritStones,
    SpiritSlots,
    MelinaSpot,
    MelinaRearm,
    RoundtableArrivalWait,
    GraceBannerNear,
    BossBannerFar,
    MirrorCheapReads,
    CoopWriteSaves,
    PassTimeMenuOnly,
    HeldDeathPlace,
    /// Spec 2026-12-09b/11 (PORT item 180; reserved in build 26, PORT item 158): a guest's rest starts Melina's first
    /// meeting (kinds 70 / 71, event 950's "is my world" on a ready guest, common event 0's inits on a client load).
    GuestRestStory,
    /// Spec 2026-12-09b/12 (PORT item 181; reserved in build 26, PORT item 160): the owner's create record sent as kind
    /// 78 and created here from it when the game's own 0x4E is refused or does not come.
    SpiritCreateAnyBlock,
    ForceParrySole,
    CritThrownHits,
    CritStanceKept,
    ScriptedLossHostDies,
    NpcSignAnywhere,
    PartnerTouchRequest,
    GraceUnloadedUnusable,
    TalkKeyOwner,
    TalkOnMirror,
    MelinaRearmInRange,
    /// Spec 2026-12-09b/13 (PORT item 182; reserved in build 26, PORT item 167): her animation changes sent as kind 75
    /// and played on the mirror with the game's own event animation request.
    MelinaAnimMirror,
    DismountWaits,
    /// Retired in build 29 (spec 2026-12-28/09, PORT item 194): `MountRealBranch`. Gates nothing.
    #[allow(dead_code)]
    MountAfterHorse,
    RiderNoSnap,
    SpectateAmmo,
    /// Spec 2026-12-09b/15 (PORT item 184; reserved in build 26, PORT item 169): a watched slot change hands the game's
    /// own flash (select byte 1) to the spectator's swapped slot formatter call; the cue if it does not read back.
    SpectateSwapHighlight,
    TitleLeave,
    ParryTwoRequests,
    CutsceneStartStall,
    TripHomeWatch,
    SceneBusyPause,
    /// Retired in build 29 (spec 2026-12-28/10, PORT item 195): `HorseAnchor`. Gates nothing.
    #[allow(dead_code)]
    HorseOriginFix,
    WhistleAfterShare,
    CritHitNoRelease,
    MelinaFaceHere,
    /// Spec 2026-12-09b/16 (PORT item 185): the watched player's pouch on the spectator's HUD.
    SpectatePouch,
    /// Spec 2026-12-28/01 (PORT item 186): a world reset's burst never closes a partner.
    SendBudget,
    ResetFastTick,
    RecvPoolLarge,
    /// Spec 2026-12-28/02 (PORT item 187): the going-home lock and the helper's reward.
    KeptGuestPrompts,
    RoleRewardVeto,
    /// Spec 2026-12-28/03 (PORT item 188): a guest's temporary map flags end with their map.
    TempFlagsFollowMap,
    /// Spec 2026-12-28/04 (PORT item 189): any party member counts where a script asks where the player is.
    PartyPlace,
    GuestOwnType,
    NetworkedFlagsNow,
    /// Spec 2026-12-28/05 (PORT item 190): a boss's next step does not stop for a dead host while a guest fights on.
    HeldHostAlive,
    /// Spec 2026-12-28/06 (PORT item 191): a visitor inside a started boss fight is marked as in it.
    FightEnteredStep,
    FightCopyMark,
    /// Spec 2026-12-28/07 (PORT item 192): the host's messages do not fill the pool while a guest's scene plays.
    SceneNetDrain,
    /// Spec 2026-12-28/08 (PORT item 193): the rest scene's lock and the stored scene wait never outlive their event.
    RestLockGuard,
    /// Spec 2026-12-28/09 (PORT item 194): a partner's mount plays the game's own jump-on.
    MountRealBranch,
    /// Spec 2026-12-28/10 (PORT item 195): a ridden horse's copy never jumps, and stands where its rider's messages say.
    HorseNoJump,
    HorseAnchor,
    /// Spec 2026-12-28/11 (PORT item 196): a map only the guest has loaded.
    GuestScriptRewards,
    OwnerTableRelease,
    GuestAloneWatch,
    /// Spec 2026-12-28/15 (PORT item 198): a hit, a gesture or a spell counts for whoever makes it.
    GuestHandWaits,
    /// Spec 2026-12-28/13 (PORT item 199): a shop table's release flag that is the story is shared; a talk's and an NPC's flag is
    /// never "temporary"; an item handed to a merchant counts for the player who handed it over.
    StoryFlagsKept,
    /// Spec 2026-12-28/14 (PORT item 200): the guest's body by the rules of the world's owner.
    GuestRandomWaits,
    GuestTeamAsHost,
    /// Spec 2026-12-28/16 (PORT item 201): boss-story flags the own world missed in builds 23-28 are set at its next load.
    StoryFlagRepair,
}

const LIVE_NAMES: [(&str, &str); 262] = [
    ("near_bits", "each game works out 'near a player' itself in a session (patch 0x140400DC9)"),
    ("host_sync", "a guest skips the host-sync wait for host-synced characters (patch 0x1403F37AD)"),
    ("claim_blocks", "the host claims its owner map's blocks as its own (0x140C96BB0)"),
    ("own_id_steam", "the game's own session id reads the Steam id in a session (0x140256000)"),
    ("guest_grace_usable", "a guest's graces are written usable (after 0x1405AB070)"),
    ("guest_players_solo", "a guest's world reads 'no other players' (MultiplayState 2/3)"),
    ("no_coop_phantoms", "world scripts see no co-op phantoms (ChrType test)"),
    ("coop_count_zero", "the co-op client count reads 0 (0x1409FA050)"),
    ("resend_owners", "the host resends its owner table to guests (0x140C96A20)"),
    ("rest_resets", "a rest resets the world on the host, and its guests follow (0x1405F48C0)"),
    ("force_players_active", "a remote player held inactive gets the force-active flag (ChrIns+0x53A bit 4); starts OFF"),
    ("flag_sync", "shared progress: graces, chests/doors/levers, bosses, deaths, NPC gifts (flag_sync.rs)"),
    ("hide_coop_messages", "the vanilla co-op messages (being summoned, summoned to defeat ...) are hidden in a session"),
    ("guest_travel", "a guest's fast travel stays in the host's world (warp core 0x1405F8E70 -> protocol 7 first)"),
    ("follow_travel", "after a trip the partner sees 'press Use to follow' and can warp there (travel.rs)"),
    ("rebuild_players", "a member's character missing after this game's reload is built again by the game (join_wait, rebuild_players.rs)"),
    ("story_flags", "shared progress: story/quest flags (talk scripts; event scripts under 10 digits), on and off, both ways"),
    ("world_flags", "shared progress: a map block's event-script flag that stayed on 20 s (lifts, bridges, NPCs moved)"),
    ("talk_sync", "NPC dialogue is heard by both players; the talker drives lines and skips; one talker per NPC (talk_sync.rs)"),
    ("cutscene_watch", "cutscene logs; a fade left black 8 s with no cutscene playing is faded back in (cutscene_watch.rs)"),
    ("npc_item_gifts", "an item an NPC's conversation gives directly (0x1405EBC80) is copied to the other players"),
    ("net_watch", "logs game packets per player (rates, gaps), Steam's link state, frame stalls (net_watch.rs)"),
    ("partner_full_update", "other players' characters are updated every frame (ChrIns force_update; no update omission)"),
    ("boss_rules", "boss fights: a player who dies spectates until the boss dies or the partner rests; their runes go to the lost runes; each gets the reward"),
    ("boss_spectate", "while held after a boss-fight death, the camera follows the partner (WorldChrManDbg camera override)"),
    ("fast_sync", "this game sends its player's movement every frame instead of ~12/s (PlayerIns+0x705)"),
    ("prompt_icons", "the follow offer is the game's own Yes/No dialog (name, grace, Yes / No); off = a message and the Use button"),
    ("guest_last_grace", "a guest's rest in the host's world becomes its own last grace (GameMan+0xB60; grace_watch.rs)"),
    ("guest_end_place", "a guest leaving / reloading comes back where it was in the host's world (home slot 0; grace_watch.rs)"),
    ("quick_tex_wait", "loads into another's world wait at most 1 s (not 30 s) for textures; starts OFF (join_speed.rs)"),
    ("quick_world_sync", "a guest's first moment in the host's world makes the characters' sync timers due (join_speed.rs)"),
    ("quick_lod_wait", "loads skip CurrentLodBlockWait's wait for map blocks; OFF: runs 46-47 the next load crashed freeing a skipped tile's grass (join_speed.rs)"),
    ("show_players", "another player's character left hidden after a load is shown once its game is in the world (show_players.rs)"),
    ("ride_in_session", "behaviour scripts read 'not in multiplayer' (env 365), so Torrent can be ridden in a session (patch 0x140412025)"),
    ("fast_block_claims", "a guest asks the host for every queued map block's state at once, not 4/s (patch 0x140C98057)"),
    ("remote_horse_summon", "another player's pending mount summons its parked horse here (horse_watch.rs)"),
    ("reentry_reads_arrivals", "a game reloading in a session reads another game's arrival messages 0x0d / 0x1f (table 0x140CB110C); OFF: the 15 s wait was 0x52, not these"),
    ("npc_solo_look", "log only: adds the NpcParam row's wander-ghost fields to each NPC's look line (the line itself is written in a session either way) (solo_rules.rs)"),
    ("reentry_reads_all", "a trip's reload (protocol 7) reads every message type from its TexStabilizeWait on (join_speed.rs); OFF: not the 15 s wait's cause"),
    ("guest_instant_lighting", "a lighting change a guest takes during its own load is instant, as the load's own path makes it (join_speed.rs)"),
    ("instant_join", "a joining guest switches its loaded world to the host's in place (no load), then both rest (instant_join.rs)"),
    ("short_fades", "the fade-out before a load, its sound fade and the fade-in after it take 0.1 s, not 0.5 s"),
    ("quick_old_map_release", "a load does not wait for the old map's delayed deletes (~10 frames); OFF (run 46's crash turned out to be quick_lod_wait's; this one is untested)"),
    ("quick_horse_wait", "HorseWait ends after 300 ms (nearby characters finish appearing after the fade) (join_speed.rs)"),
    ("guest_rune_drop", "a guest who dies drops its runes where it died, seen only by itself, and finds them again at home; a Sacrificial Twig or its tear keeps them, as alone, and a script moves them out of a closed arena (6 patches)"),
    ("items_both", "unique treasures and event rewards one player gets, the other gets too (per-character ledger, items_both.rs)"),
    ("grace_map", "a guest's map shows its own graces and the host's while in the host's world; writes go to its own save (grace_map.rs)"),
    ("session_items", "two items in every inventory: Co-op: Open / Close World (host) and Co-op: Join / Leave World (guest) (session_items.rs)"),
    ("quick_net_tick", "the game's network thread wakes every 8 ms instead of 33 ms once a session has settled; a join, this game's loads and another player's loads keep 33 ms (net_watch.rs)"),
    ("solo_flasks", "a guest's flasks after a load are its single-player ones: no phantom cut, the normal refill (0x140AFDB94, 0x140AFDDAD)"),
    ("cutscenes_kept", "cutscenes keep reaching a guest after a boss kill or its death (no skip mark: 0x140598899, 0x14059DED9)"),
    ("no_distance_limit", "no 'too far from the host' warning or countdown for a guest (0x1405AF2CE)"),
    ("full_runes", "runes from kills and bosses are the single-player amount for both players (0x140653CB4, 0x140652C34, 0x140595B61)"),
    ("own_progress", "a guest's graces, stakes of Marika, visited regions, map and safe ground are its own (solo_feel.rs)"),
    ("solo_items_spells", "items and spells are not refused as 'multiplayer' (player count / region checks read single player)"),
    ("spirit_ashes", "spirit summons work in a session: they follow their own summoner (solo_feel.rs)"),
    ("home_keeps_state", "a guest gets home with the HP, FP, flasks and items it had when it left (no home record restore)"),
    ("guest_solo_state", "a guest's world reads 'single player' (MultiplayState 4 true, invasion states false)"),
    ("door_fog_own_world", "the door and fog scripts that ask 'own world?' get the single-player answer on a guest (90005501, 90005881, 90005883)"),
    ("personal_flags", "a guest's NPC gift / key item / event item flags (400xxx, 700xxx, 710xxx, 720xxx) go to its own save"),
    ("guest_pass_time", "a guest's 'pass time' at a grace passes the time in the host's world"),
    ("pickup_saves", "a pickup is saved at once (the game's 60 s save limit skipped for it)"),
    ("quiet_kept_session", "no 'room closed' / 'bad connection' messages while the session is kept (stay_connected)"),
    ("spirit_sharing", "both games see each other's spirit summons (the game's Colosseum buddy packets 0x4E/0x4F, solo_feel.rs)"),
    ("instant_leave", "a guest that leaves is back in its own world in place, with a world reset instead of a load (instant_leave.rs)"),
    ("spirit_cleanup", "shared spirits: deletes sent before a load, a create replaces a copy already there, creates re-sent to a member that finished loading (spirit_share.rs)"),
    ("leave_events", "an instant leave after a load in the host's world starts the own world's events again (common + loaded blocks; instant_leave.rs)"),
    ("own_pickups", "each player picks up its own map treasures: no copy for the others, the item stays on their ground (items_both.rs)"),
    ("quiet_items", "copied rewards, NPC gifts and remembrances arrive with only the game's own item popup, no extra message (items_both.rs, flag_sync.rs)"),
    ("death_hold", "a death in a session while another player lives holds the whole death sequence (no YOU DIED) and spectates after the death animation (boss_rules.rs)"),
    ("spectate_hud", "while spectating, the HUD's HP/FP/stamina bars show the watched player (spectate_hud.rs)"),
    ("reload_at_host", "a dead guest's reload goes to the host's place (or the host's grace when it is dead too); a map move waits for the host's place (respawn_target.rs)"),
    ("more_doors_own_world", "the Chapel doors and the other door/lever scripts seen in test 2 get the single-player 'own world' answer on a guest (solo_feel.rs)"),
    ("follow_host_warps", "every warp of the living host that is not a fast travel (story warps, waygates, coffins, scripted trips) takes a living guest along without a prompt (travel.rs)"),
    ("follow_host_moves", "a living player moved by a cutscene without a load (the Grafted Scion's loss) tells the others; a living guest left behind is warped to that spot, a dead player respawns there quietly (follow_host.rs)"),
    ("respawn_near_living", "a dead player respawns next to a living player when its held death ends, and follows a living player's trip quietly; the host too (follow_host.rs, respawn_target.rs)"),
    ("spectate_items", "while spectating, the HUD's bottom-left slots (weapons, quick item, spell) show the watched player's items (spectate_items.rs)"),
    ("quit_no_crash", "at exit the game leaves its still-owned file devices to the process end instead of destroying them (the 0xc0000374 quit crash; solo_feel.rs)"),
    ("world_changes", "world changes (Erdtree, Ashen Capital, Sealing Tree) reach a guest only if it was there: the host-only grace map in the host world, shared grace-offs, era checks, each change written into the guest's own world when it happens (docs/WORLD-CHANGES-PLAN.md)"),
    ("story_choices", "the main story's flags (0-999: Frenzied Flame, Melina, Ranni, the world changes) go host -> guest only; a guest's own choice in the host's world stays its own (flag_sync.rs, risk P4)"),
    ("guest_great_runes", "a guest's active Great Rune works (the rune apply's 'host-like player' test answers yes), and its death ends it as in solo (solo_feel.rs)"),
    ("guest_item_events", "a guest's Pureblood Knight's Medal and lift medallions (events 920, 922, 930: 'is this my world') work in the host's world (solo_feel.rs)"),
    ("guest_drops", "a guest's enemy drops and treasure rolls roll as a single player's (the lot filter's co-op test, flag_sync.rs)"),
    ("guest_spells", "every spell a player may cast may be cast by a guest (MagicParam: the phantom flag follows the player flag, solo_feel.rs)"),
    ("npc_steps", "an NPC's quest step (a group turned off, one flag turned on) is shared whole: all or nothing, NPC quests only at the same step on both games, the guest's own world too (flag_sync.rs, docs/NPC-STEPS-AND-HANDINS-PLAN.md)"),
    ("handins_together", "a quest hand-in needs the item on every player at the same NPC step, and takes it from each of them (flag_sync.rs handins, docs/NPC-STEPS-AND-HANDINS-PLAN.md)"),
    ("guest_interactions", "every door, lever, lift and other script the guest works by hand (action button / ObjAct) answers 'my own world' and 'may update this map' on the guest, in every area; boss fog gates stay the host's (solo_feel.rs, docs/TEST-3-FIX-PLAN.md)"),
    ("grace_list_repair", "a grace that reads lit but is missing from this game's own grace list (lit by the other player first) is lit the game's own way when its check runs, so it can be rested at; starts OFF since build 25: its test reads the database item's +0x10, which is not the list level, so the repair never took (PORT items 130, 155); off: the 'missing' line only, no write (solo_rules.rs, docs/TEST-3-FIX-PLAN.md)"),
    ("guest_boss_fog_first", "a guest may go through a boss fog gate before the host: it gets the prompt and the walk of the owner's half of every boss fog (9005800 and its copies, found by what they do), sets the traversed flag that starts the fight, and the host follows through its own prompt (the host stays the boss's authority; solo_feel.rs, docs/plans/2026-12-28/12)"),
    ("guest_world_drawing", "a map script that only shows or hides assets and effects (the white walls that keep a summon in the host's area) answers 'my own world' (and 'I am the host') on the guest, so it draws what the host's game draws, in every area (solo_feel.rs, docs/TEST-3-FIX-PLAN.md)"),
    ("ask_owners_at_join", "a guest whose instant join finds no block-owner table, or blocks with no owner, asks the host for it as it does after a load (solo_rules.rs)"),
    ("session_repeat", "the host's game session is made again and a guest joins again in the same game process once the old session is fully gone; a leave during a join is held; the published session lobby is withdrawn when the session ends (session_probe.rs)"),
    ("host_keeps_session", "the host's game session stays up when its last guest leaves (needs stay_connected), so the same guest comes back without a new session (solo_rules.rs)"),
    ("session_flow", "the session items follow the configured role, F9 / F10 match them, and every state is said on the game's message line (session_flow.rs)"),
    ("held_flags", "a flag another game shares while this game changed it in the last 90 s is no longer dropped: when both games read the same, a guest's own world gets it; when they differ only because of the game's own sync, the sender is asked for its state 3 s later; a flag this game's own scripts set differently is left alone (flag_sync.rs, docs/plans/2026-12-04/02-world-state-drift.md)"),
    ("net_flags_home", "a map flag this game's own script sets is shared and written into a guest's own world after 20 s also when the game's own sync carried that flag earlier in the run (flag_sync.rs)"),
    ("pickup_flags", "a guest's map pickup and item copy set their item flag in its own save at once; 'already have it' follows the character's own save, the name-keyed ledger only when the save cannot be read; item flags written by the game's own sync are not counted as taken (flag_sync.rs, items_both.rs)"),
    ("map_flags_only", "an event-script flag under 8 digits that is not a shared story flag (key items, shop stock) is never sent as a map flag, and one that arrives is refused (flag_sync.rs)"),
    ("reset_temp_flags", "a guest that follows the host's world reset turns its stale temporary map flags (thousands digit 2 or 5) off without sending anything, then takes the host's values for them (flag_sync.rs)"),
    ("build_warning", "a player whose partner runs another mod build is told on the game's message line who must restart the launcher (build_info.rs); the log lines are written either way"),
    ("log_privacy", "the run log and forwarded lines carry player ids only as keyed peer tags and no user folder name; switched off, lines are written as they are and the launcher still cleans what it sends (logger.rs writer thread, privacy.rs)"),
    ("pad_glyphs", "button prompts show the PlayStation pictures the game already carries when the pad style is DualShock 4 or DualSense (the glyph name getter 0x140D13DF0, checked against the live layout each time; pad_glyphs.rs)"),
    ("pad_menu_entries", "the game's own \"Device for On-Screen Prompts\" row also lists DualShock 4 and DualSense (the row's list answers through our table; find 0x140963E90, pick 0x140962A20); without it the row is the game's and [input] pad_glyphs decides (pad_glyphs.rs)"),
    ("pad_picture_probe", "log only: which per-platform controller picture nodes the PC menus contain, seen when the Key Bindings and Controller Settings dialogs are built (0x140D87970; pad_glyphs.rs)"),
    ("fight_needs_boss_here", "a living player's boss fight counts only while a boss bar's boss is in its own area or for 15 s after a fight cutscene; a dead player held through a move inside a fight respawns next to that player quietly once its fight is over, never during its own cutscene; a player at 0 HP never sends its place as alive (boss_rules.rs, follow_host.rs, grace_watch.rs)"),
    ("spectate_camera_guard", "a living player that is not held as a spectator never keeps the spectate camera override; one left behind is cleared (door prompts follow the overridden character) (boss_rules.rs)"),
    ("draw_watch", "log only: every asset show/hide, asset effect, map part and ObjAct state the world's scripts run (bank 2005/2006/2012 handlers; draw_watch.rs)"),
    ("objact_watch", "log only: why an ObjAct door, lever or chest shows or refuses its prompt on this game, and whether the other game's door use arrived (finder 0x1405C1080, reach 0x1405B98B0, press 0x1405BBC20, uses 0x1405C04A0 / 0x1405C05D0; objact_watch.rs)"),
    ("door_watch", "log only: the script door and lever prompts (action-button regions): region edges, verdict changes and a per-load summary (door_watch.rs); with it off at start the region function is not hooked"),
    ("wall_watch", "log only: the multiplayer-only wall assets: the asset manager's multiplay mode, per loaded block, and this player's multiplayer-forbidden flag (wall_watch.rs)"),
    ("script_watch", "log only: world conditions keyed by map block, every map's start-up scripts dumped in full, map-owner / character-type / multiplayer-state askers dumped, talk questions with a per-load budget (solo_rules.rs, door_watch.rs)"),
    ("no_multiplay_walls", "no multiplayer-only walls: the asset manager stays in single-player mode in a session, except in Colosseum matches; it also skips the area-multiplay answer, so the game's own mode for a player alone needs this and solo_items_spells both off (0x1406D85DA; solo_feel.rs)"),
    ("reset_after_cutscene", "no world reset runs while this game's cutscene plays, a load runs or a map exit runs; it runs once the scene has been over 1 s, or is dropped if this game loaded meanwhile (solo_rules.rs)"),
    ("epilog_bound", "a guest's cutscene end wait that waits only on the end-of-scene time/lighting is closed 1 s after the host's scene ended (at most 3 s); an area wait after 20 s; out of a session or in a trip home after 2-3 s (cutscene_watch.rs)"),
    ("fade_rescue_alone", "the black-screen rescue (a fade black 10 s in normal play) also works out of a session (cutscene_watch.rs)"),
    ("epilog_watch", "log only: the cutscene end wait's inputs, each end wait's length and how it ended, a trip home that does not finish (cutscene_watch.rs)"),
    ("recv_pool_watch", "log only: the network library closing a connection for an empty receive pool (net_watch.rs)"),
    ("guest_objacts", "on the guest only, in memory only: the action-button rows the game hides in another player's world (invalid flag 201: doors, levers, lifts, other interactables) are opened; each goes back when the session ends, the role changes or this switch goes off (guest_objacts.rs)"),
    ("scripted_loss_ends_fight", "a living player's boss fight ends at once when it stands outside the area of a scripted loss's boss (the Grafted Scion's move); a held death's quiet release waits until this game's cutscene has been off 1 s (boss_rules.rs)"),
    ("spectate_at_death_end", "a held death spectates the living player as soon as the game ends the death animation (its first death step), not 4 s later (boss_rules.rs)"),
    ("melina_watch", "log only: item gives with their caller (also out of a session), the cutscene event instruction's arguments and the guest's wait slot, event 950's verdicts at each restart and its flags at its cutscene, the talk script behind Melina's flags; the grace talk object, Melina's spawn and dismiss requests (flag_sync.rs, cutscene_watch.rs, door_watch.rs, talk_sync.rs, solo_rules.rs)"),
    ("talk_once", "a listener starts the same talk line of the same NPC at most once in 0.5 s (talk_sync.rs)"),
    ("forward_priority", "the guest's forwarded log leaves out probe and periodic network lines, sends boss, session, cutscene and door lines first, and carries the guest's time (forward.rs)"),
    ("revive_players", "a player who died and came back in the session is drawn again on this game: its copy's death fade is undone in place once it has loaded (revive_players.rs)"),
    ("horse_origin_probe", "log only: each remote horse's block and origin fields, its rider's and this game's own at creation, around the summon and at 0.1-5 s, block changes, a horse inactive again, the sync timers (horse_watch.rs)"),
    ("smooth_partner", "the other player's character follows its updates smoothly: the game's chase uses at least two frames as its time base (partner_motion.rs)"),
    ("smooth_partner_more", "with smooth_partner on: three frames instead of two (a little more lag, smoother on a jittery link); starts OFF (partner_motion.rs)"),
    ("debuff_skip_scripted_loss", "a death in a scripted-loss fight (the Grafted Scion) gives no death debuff, on either game (features/death_debuffs.rs)"),
    ("emaciation_tenth", "Emaciation slows stamina regen by a tenth (never below about half), not to a third; the debuff row's other stamina fields are cleared (death_debuffs.rs)"),
    ("stamina_watch", "log only: every effect that changes stamina regen with its row values, the measured regen rate, the event-SpEffect log by effect instead of a 600-line cap (solo_rules.rs, diag.rs, stamina_watch.rs)"),
    ("debuff_messages", "the death debuff messages (afflicted, deepen, cleansed) also go on the game's own message line, which a player sees with the overlay off (features/death_debuffs.rs)"),
    ("melina_share", "the host's acceptance of Melina's offer reaches the guest's own save whole (meeting and acceptance flags, the whistle once); grace conversation flags are never shared; a gift copy is not doubled (flag_sync.rs)"),
    ("boss_talk_local", "a boss's battle lines play only from each game's own copy of its talk; they are never reported to or played from the other game (talk_sync.rs)"),
    ("talk_no_echo", "a shared talk line is played once: no report bounces back, a finished line is not started again, a line this game played itself is not started from a report (talk_sync.rs)"),
    ("boss_death_line_quiet", "while another player still fights, the boss line that starts as this player dies is ended at once (talk_sync.rs)"),
    ("talk_watch", "log only: every talk report sent or received with the entry's state, the boss classification, boss scripts' talk questions, the time a relayed talk start takes (talk_sync.rs, solo_rules.rs)"),
    ("npc_plain_look", "in a session, NPCs the game makes wander ghosts for a visitor (Kale, Ranni) are created solid on the guest, as on the host; an NPC-host ceremony keeps its ghosts (solo_rules.rs)"),
    ("sign_watch", "log only: each NPC summon sign placed (event, NPC, flags), each summon from a sign with its caller and party count, the sign flags' edges (sign_watch.rs, flag_sync.rs)"),
    ("quick_wanted_reply", "this game answers the other game's wanted-characters list at once instead of on its 3 s timer, so characters it owns (the partner's summoned horse, enemies) are shown sooner there (join_speed.rs, net_trace.rs)"),
    ("horse_sync_nudge", "a summoned remote horse still not shown has its character handshake asked again when its block changes and at 0.5 s and 2 s (horse_watch.rs)"),
    ("spectate_skill", "while spectating, the skill box shows the watched player's Ash of War, greyed and FP-marked as theirs; empty before their first message, never your own (spectate_items.rs)"),
    ("leave_watch", "log only: for 90 s after an in-place leave and after each own-world load, the grace talk questions and their answers, the graces' conditions and database entries, flags 200-202, the player's button gate (leave_watch.rs, solo_rules.rs)"),
    ("no_grace_gift_copy", "an item the grace menu gives (a flask upgrade) is not copied to the other player as if an NPC gave it (flag_sync.rs)"),
    ("os_check_budget", "this mod's log probes ask the OS about memory at most twice a second; a probe that would have to ask more skips its line or asks again later; the checks that behaviour depends on and the once-a-load or once-a-session checks are not limited (door_watch.rs)"),
    ("melina_share_guest_first", "with melina_share: a guest's own acceptance of Melina's offer in another's world also reaches the host's own save whole (951, 953, 4680, 4681, the whistle once), taken once the host's own grace conversation is closed, and the host passes it on to its guests; the host's talk never gives a second whistle (flag_sync.rs)"),
    ("rejoin_watch", "log only: every call of the join veto method outside our own join, the network container's cleanup and establish handlers, the Steam side channel's full state before the first send and on a failed send, sends after a goodbye (session_probe.rs, coop.rs, steam.rs)"),
    ("boss_clear_stays", "after a boss kill in a session the guest's return home does not run and its departure event is not sent to the others (its reward and its own game's copy stay), and every game drops a member's departure event at the read, so nobody is hidden or starved (boss_clear.rs)"),
    ("unread_guard", "a member's per-frame character sync, read steadily, unread for 3 s while its packets keep arriving and it is not loading: a warning and one re-arm of its copy (at most 3 a member a session); no discard (net_watch.rs)"),
    ("boss_clear_watch", "log only: every 0x0e event in and out, and for 30 s after a boss flag the copies' draw state, read ages, the guest's helper-state fields and its item dialog (boss_clear.rs)"),
    ("death_restart_runs", "a death restart's go-home always runs, whatever the HP (the Chapel holds the world owner at 1 HP); a death warp is not a living trip; respawn_target says dead once its go-home ran, while it is pending (solo_rules.rs, boss_rules.rs, respawn_target.rs)"),
    ("death_move_follows", "the host's death restart in a scripted-loss map is the story's move: a living guest follows, a held guest is released there; a guest's own jump after a Scion win moves it on and the host is told (follow_host.rs, boss_rules.rs)"),
    ("hook_timing", "log only: the time spent in the hot hooks (world conditions, the session's per-member read and send, the OS memory asks) per 2 s, and their share of any frame of 250 ms or more (net_watch.rs)"),
    ("veto_levers_own_calls", "the join veto hook's levers (the socket holder, bit 2, the session-established handler) and its once-a-process latch run only for this mod's own join or create on its own container; the game's own calls (test 8: one about 2 minutes after a load) are left to the game, so joining needs no restart (session_probe.rs)"),
    ("send_auto_restart", "the side channel's sends ask Steam to restart a broken session (a session left failed by a partner who quit) instead of being refused, so the next link reaches the friend without a restart (steam.rs)"),
    ("join_rebuild", "the guest's join never blocks for the process: the socket holder is landed in our own join and read back, a holder the game released or replaced is rebuilt or used, a stuck lobby waits per request, and every request ends with a reason; only differing join bytes refuse, with a version sentence (session_probe.rs)"),
    ("host_repair", "the host's create driver never stops for a state it can rebuild: a torn-down or cleaned network container is repaired with the game's own cleanup and the first create's levers, failed creates back off, a long drain waits; only differing bytes refuse (session_probe.rs)"),
    ("link_lifecycle", "the side channel's link ends cleanly: a received goodbye ends it at once with no further send, every end closes the Steam session once the partner can take it, a link start closes a broken leftover, a refused send repairs itself, a lost link ends, the old game-link ping closes its channel (coop.rs, steam.rs, session_probe.rs drive_p2p)"),
    ("rejoin_retry", "a guest whose join failed for a reason that can pass tries again by itself while its partner's world is listed (3 to 30 s apart, at most 5 minutes) and says it could not reach the partner only at the end; a host whose own lobby was lost waits longer for the old one to go (auto_session.rs, session_flow.rs, steam.rs)"),
    ("session_drop_watch", "log only: what drops a session and refuses a rejoin: the host's type-6 send step with its session state, member, earlier reset and last suppressed leave, each member that joins the session's list, every member's connection state at a guest's rest and at each load end on the host, the host member's state at a guest's leave request and each change of it (session_probe.rs); the refusing session-request callback, its line, the dispatcher dump, the ping context and the crash block are written anyway"),
    ("intro_keeps_world", "a guest's boss intro and any script that hands the world's owner a boss, a bar, a banner, a multiplayer event or a cutscene with a warp keeps the game's own world answers; a world test that skips a cutscene keeps its true answer (solo_feel.rs, solo_rules.rs)"),
    ("guest_fog_follow", "on a guest, the visitor's half of every boss fog (9005801 and its copies: a script that asks for a co-op phantom and nobody else) sees this player as a co-op phantom, so the guest can follow the host through; the guest-first path is used while nobody is through, or while no visitor's half offers the way in (solo_rules.rs, solo_feel.rs)"),
    ("boss_start_any_player", "on the host, a boss start's 'player inside the start region' (or within a distance of the boss) also counts a living guest's body, so a guest that walks in first starts the real boss (a first encounter pulls the host in with the intro); it waits while the host is loading, finishing a guest's join or in a cutscene, before a first encounter's intro also while it is dead or held, and a guest that went on into the fight meanwhile still counts (boss_start.rs, party_view.rs; off in the switch file at start with party_place off too: not hooked)"),
    ("boss_target_watch", "probe: who each boss targets once a second in a fight (the host's own death in it included), the guest copy's type and team as the host sees it, the guest's own type and team, sprint stamina on both roles with the battle state unknown (R2 stopped, PORT item 129); fight lines get their own caps per fight (boss_watch.rs, motion.rs)"),
    ("boss_retarget", "on the host, a boss whose target is the dead or held host while another player lives in the fight gets the game's own target clear and replan; a boss with no target for 3 s gets the game's replan (boss_watch.rs)"),
    ("guest_in_battle", "reserved: not built in build 24 (see PORT item 129)"),
    ("wipe_reset_first", "after a wipe (everyone down in a boss fight) a guest clears the fight's temp flags before its reload and a stale bar is taken down at its load end, so no one keeps a boss bar (boss_rules.rs, flag_sync.rs, solo_rules.rs)"),
    ("grace_gate_watch", "probe: after every own load in a session, the grace prompt's inputs near a grace (talk answers, button gate, disables, bars, death mark) for 90 s (leave_watch.rs)"),
    ("hold_by_place", "a death in a boss fight is held, kept held and spectated when the other player's fresh place message says alive in this fight, even when this game's copy of it reads dead or stale (boss_rules.rs, respawn_target.rs)"),
    ("grace_gate_clear", "reserved: answered by kept_guest_prompts (see PORT items 130 and 187)"),
    ("award_one_at_a_time", "reserved: answered by kept_guest_prompts (see PORT items 131 and 187)"),
    ("item_dialog_watch", "probe: every award's dialog state, each item dialog's open, close and replace and the item-get queue's fill and emptying with the buttons pressed (asks for the read-only pad capture in a session), and a warning for a replaced dialog left listed (item_popup.rs, boss_clear.rs)"),
    ("melina_mirror", "Melina at a grace is shown on the other players' screens beside the player she talks to, listen-only, by their own grace controller; only the talking player's game ends her; off in this file at start: build 23's hooks (talk_sync.rs, melina_mirror.rs, solo_rules.rs)"),
    ("roundtable_trip", "a guest's yes to Melina's Roundtable offer takes the guest there in the host's world (the host may follow); the arrival flags go into both saves; trip flags are never shared (travel.rs, flag_sync.rs)"),
    ("world_mirror", "a guest's view of the host's world gets the host's NPC spot flags (each loaded block's x9xxx group) and the NPC quest blocks 3100-4999, which the game never sends, so NPC setup events show the host's NPCs; nothing goes into the guest's own save (world_mirror.rs, flag_sync.rs)"),
    ("presence_diff", "probe: character enables logged on both games; 10 s after a mirror the guest names every character or asset the host shows and it hides, with the deciding event (world_mirror.rs, draw_watch.rs)"),
    ("revive_watch", "probe: a revived partner copy's animation, ragdoll, death-done latch and death flags at +1, +3 and +10 s, a warning when its death handler runs again, and its animations for 10 s (revive_players.rs)"),
    ("revive_full", "reserved: not built in build 24 (see PORT item 134)"),
    ("guest_npc_signs", "the guest sees exactly the gold summon signs the host's game shows, a guest touch summons that NPC through the host's game, and field signs are mirrored (sign_watch.rs; the sign add and summon hooks are placed when this or sign_watch is on)"),
    ("log_budgets", "log caps per load, per talk script and per trace window instead of one per session; no trace lines for messages to this game itself or per movement message; stats and roster only on change (solo_rules.rs, net_trace.rs, net_watch.rs, presence_probe.rs, session_probe.rs, stamina_watch.rs)"),
    ("os_query_budget", "OS memory queries limited to 2 ms a frame for budgeted callers and the slowest query named every 10 s; game regions proven never released within a load kept for the load (only if built) (door_watch.rs)"),
    ("combat_watch", "log only: every parry and every hit between a player and anything else (who decided it, what was sent), the combat messages one by one in fights, the enemies' copies (animation starts, update rate, 0x04 gaps), which game runs which enemy, HP lines with their own allowance, guard recoil and stance breaks (combat_watch.rs)"),
    ("fast_enemy_sync", "this game sends the positions of the enemies it runs every frame instead of every 83 ms, whenever every game in the session says it can take it, paused around loads (enemy_sync.rs)"),
    ("smooth_enemy", "an enemy copy that gets an update every frame is chased with at least two frames as its time base, as the other player is (partner_motion.rs)"),
    ("parry_claim_watch", "log only: every parry claim on both games (sent, received, applied or refused with the reason, the lead, whether the owner's own game also parried it, the parrier's copy around it); without parry_claims, the claim goes as a side-channel word and the owner logs what it would have done (claim_watch.rs)"),
    ("crit_every_enemy", "crit co-op reaches every enemy: the open field and every dungeon, castle and boss arena set, in a session another player's hit lands only during a crit (thrown, or the get-up), at the damage apply's crit gate, never the thrower's own hit, never on players, phantoms or summons, solo stays vanilla; off: build 23's open-field-only clear (features/crit_coop.rs)"),
    ("death_gate_clear", "a guest's own death after a boss clear it stayed for: the death chain's stop byte (its owner +0xC, set by BlockClear2 on a phantom) is cleared at the death start and set back once that death's go-home ran; off: the byte is left as the game set it, the line still logs it (boss_rules.rs, PORT item 143)"),
    ("death_restart_driver", "an own death that is not held and whose chain stops (no step 5 s after 4042, no go-home 12 s after the death with the chain's sends quiet, no go-home 8 s after the death step, or a host rest, story move, session end or every partner gone after 4042 + 4.5 s with no step) is finished from where it stopped, once per death: the guest step, the host step, the stay-in-session reload; off: the watchdog only logs (boss_rules.rs, PORT item 143)"),
    ("boss_clear_joinable", "a boss kill leaves a kept host session open to joiners: the kill's 'close to joiners' gets +0x18 back after it (or is skipped while a player is still arriving, whom it would kick), and every roster add on the host clears a stray +0x18 first; off: build 24's closed-after-a-kill session (boss_clear.rs, session_probe.rs)"),
    ("kick_reopen", "when the host's game kicks the linked partner from a kept session (a refused rejoin), the host reopens its world by itself once it is alone and quiet (no load, cutscene or warp), the side lobby kept, and tells the guest; the refused guest waits for it; off: build 24's kick and retries (session_probe.rs, features/auto_session.rs)"),
    ("copy_flip_watch", "log only: a remote player's copy flickering between two places (counted frames, the moving block words and chunk position, its ride link and horse), each ride end of a remote rider, and the partner window line written also when shifts or snaps pile up (partner_motion.rs, horse_watch.rs)"),
    ("ride_end_resync", "a remote rider still linked to its horse after its ride ended (or flickering while linked) is unlinked through the game's own ride end (horse_watch.rs)"),
    ("copy_flip_rebuild", "reserved: not built in build 27 (see PORT item 176)"),
    ("horse_copy_vanilla_sync", "another player's horse copy that nobody rides (a ridden one: horse_no_jump) is chased as in build 23 (no enemy floor) and this game sends its own horse's positions at the game's own rate while fast enemy sync runs (partner_motion.rs, enemy_sync.rs)"),
    ("intro_by_walker", "a boss intro belongs to whoever walks in: a guest-walker start answers the host's warp test 'another world' (no warp, no pull), the walker guest gets the skip prompt and its skip goes through the host, the host's own prompt is withheld meanwhile; a walker alone in its fight owes the wipe and the host confirms it; off: build 24 (the host controls and skips every intro, a guest-walker start pulls the host in) (boss_intro.rs, boss_rules.rs, solo_rules.rs)"),
    ("intro_far_none", "a far partner gets no intro: a guest far from the host's start drops its 0x68 (and its own 2002 step does not wait), a host far from a guest walker holds its start until the walker's scene ends, and a guest's walk into a boss whose block the host has not loaded is refused with a message; off: everyone sees every intro (boss_intro.rs, net_trace.rs, solo_feel.rs)"),
    ("boss_start_distance", "retired in build 29: the host reads the guest's copy itself (party_place)"),
    ("far_boss_on_guest", "reserved: not built in build 25 (see PORT item 146)"),
    ("parry_claims", "one parry verdict: a partner's parry counts as its own game judged it; the game that runs the enemy leaves that partner's copy-parries to it and applies its claim (the stagger) unless the enemy is dead, thrown, already parried in that window or in a scripted play; off: build 24's copy-parries, claims logged as would apply (parry_sole.rs, claim_watch.rs)"),
    ("spirit_stones", "the rebirth monuments are told 'not in multiplayer' in a session (talk env 234), and a stone set by a monument's command opens the bell after 1 s near it even without the stateInfo-373 effect, so host and guest can use Spirit Ashes; other talk scripts that ask env 234 are logged and left as they are; off: build 24 (ashes greyed in every session) (features/summons.rs)"),
    ("spirit_slots", "a guest's own spirits get a spawn slot of their own (the game's answer 255 refused every guest spawn); a partner's spirit create never deletes this game's own spirit, player or another owner's copy (dropped and logged, the owner sends it again once the entry frees); off: build 24's spirit sharing (features/summons.rs, spirit_share.rs)"),
    ("melina_spot", "a mirrored Melina stands and faces exactly as on the resting player's game: the sender records where its game placed her, the receiver overwrites its own game's pick after it (the block bridge, else the sender as drawn here); off: the game's own placement beside the watching player, as build 24 (melina_mirror.rs)"),
    ("melina_rearm", "a mirrored Melina's SHOW not created within 2 s tries the next grace talk script with the same key and stays pending, so a heartbeat re-arms it when the watching player walks up; off: one arm try per SHOW, an unarmed SHOW is dropped, as build 24 (melina_mirror.rs)"),
    ("roundtable_arrival_wait", "a guest's Roundtable arrival is checked every frame for 5 s after a load (the block id updates after the first in-world frame), so the arrival state (104/105/945 on, 11109786 off) is written into its own save on a real arrival; off: one check on the first in-world frame, as build 24 (where it never matched in play) (travel.rs)"),
    ("grace_banner_near", "a partner near a grace another player discovers (its map block or a neighbouring open-world tile, within 50 m) gets the game's LOST GRACE DISCOVERED banner with its sound and the place name, a far one our text; a grace the partner's touch lit is not sent back as this player's, and the guest's 'added to your own world' stays in the log for it; off: build 24's text rule (game_banner.rs, flag_sync.rs)"),
    ("boss_banner_far", "a player whose game did not show the felled banner of a boss another player killed gets the game's banner with that player's type once it can see it (no load, cutscene or death screen; up to 60 s); off: no banner for a far player, and never our old text (game_banner.rs)"),
    ("mirror_cheap_reads", "the world mirror reads the flag manager's groups and per-world tree only inside the flag heap it learns once per load (one OS memory query, a few at most), never one query per read; the host re-reads the asked groups every 5 s (sooner after a load); draw_watch's lines keep their page answers 10 s; the slow-frame line counts OS queries once; its per-world tree walk (no 8192 cap) lets a guest write the host's per-world flags for the first time; off: build 24's per-read OS checks and their hitches, and build 24's tree walk, which wrote nothing (world_mirror.rs)"),
    ("coop_write_saves", "co-op writes into a guest's own world are saved: the game's save is asked for 2 s after the last one, and pending-home-flags.txt writes again at the next first load the ones a quit or crash lost (not saved, not changed since); off: no save request and no pending file, the first-load check still logs (flag_sync.rs, home_flags)"),
    ("pass_time_menu_only", "only a guest's grace menu 'pass time' goes to the host (not its event scripts' or loads' time sets), and the host ignores a request within 60 s of its own clock (an echo); off: every guest time set is sent and applied (build 24) (solo_feel.rs)"),
    ("held_death_place", "this player's held death (or its death in a boss fight) sends its place at once and every second while it lasts, saying dead, with its block and the fight flag, so the other game's wipe test always has a fresh dead place; off: build 24 (a dead player's place only while the other player asks or is dead) (respawn_target.rs)"),
    ("guest_rest_story", "a guest that has not met Melina meets her at its own rest: the two events that play a scene off a rest (950, 3041) are told 'this is your world' on a guest, play their scene on this game, are skipped by this player and end by themselves, and neither send nor take the shared pass; on a load into another's world common event 0 starts 950 and its counters (960), its other own-world inits stay skipped; off: build 26 (a guest's rest never starts the meeting) (solo_rules.rs, boss_intro.rs, cutscene_watch.rs)"),
    ("spirit_create_any_block", "each own spirit create record (0x48 bytes) also goes to the members over the side channel (progress kind 78); a receiver whose 0x4E reader refused a create in the last 1 s, or that saw no create read for that handle within 1 s of the record, calls the create read itself with the record in the spirit step (through the build 25 slot guard); the game's own create always wins; off: build 26 (the game's own 0x4E only) (spirit_share.rs)"),
    ("force_parry_sole", "one parry verdict covers the force parry too: the game that runs the enemy leaves a partner's copy-parry at the defender's force-parry block to that partner's game as at the parry block, and its claim (the stagger) decides; off: build 25 (the force parry judged on the enemy's owner's game too) (parry_sole.rs)"),
    ("crit_thrown_hits", "crit co-op: the other player's hit on an enemy being riposted goes past the hit test's invincibility check while the enemy is thrown, a partner copy doing the crit counts as the thrower, and the window is the thrown phase plus while the crit flag stays up after the get-up; off: build 25 (hits only on the last thrown frame and a fixed 3 s tail) (features/crit_coop.rs)"),
    ("crit_stance_kept", "crit co-op: a hit the crit gate opened takes HP but no stance (its stance damage is zeroed in the apply that runs), so a riposted enemy is not staggered again and again; off: opened hits take stance (build 25) (features/crit_coop.rs)"),
    ("scripted_loss_host_dies", "the Chapel's scripted loss is decided by the party, not by the host's body: while another player stands in the fight, the loss event's two tests on the host (dead, 1 HP) answer no and its immortality 2004[12] is off, so a host who drops dies like the guest (held, spectating) and a win or a wipe ends the fight; alone, or once the others are down: the game's own; off: build 25 (the host's 1 HP or death ends the fight for both) (boss_rules.rs, party_view.rs, draw_watch.rs)"),
    ("npc_sign_anywhere", "a guest's gold NPC sign without the host near: the sign event's area test passes on the host when a guest's own test says it stands at the sign, the host tells the guest each sign is available (in its map, room in the party, not asked) instead of 'shown', and answers a guest's request without its own shown byte; with guest_npc_signs; off: build 25 (the guest's sign shows and answers only while the host's game shows it) (sign_watch.rs)"),
    ("partner_touch_request", "a grace another player discovers is lit here through the game's own touch request (as a Client's game lights the host's), on the host too, once its block is loaded, so walking up later replays no LOST GRACE DISCOVERED; a guest's grace lit only by the host's flag gets the same request before its check (its list entry, the sit test's +0x12); off: build 25 (the host's own touch replays the find; the guest's grace lit by the flag only) (game_banner.rs, solo_rules.rs)"),
    ("grace_unloaded_unusable", "a guest's grace whose map block is not loaded answers 'not usable' (the grace check's lift for an unresolved asset and talk env 37), so a grace left listed after a trip out offers nothing (the Table's prompt at other graces was not this: its flag stayed on, temp_flags_follow_map); off: an unresolved grace answers usable (build 25) (solo_rules.rs)"),
    ("talk_key_owner", "NPC talk is keyed by its owner too (the entity of the character a talk script's instance names, else the script's order), a key's END goes only after none of its scripts played for 2 frames, and a received line starts on the script with the same owner; off: build 25 (keyed by talk ESD and block, END per script) (talk_sync.rs)"),
    ("talk_on_mirror", "a relayed Melina line (talk ESD 3000) starts only on her mirror's own talk script, held while her mirror is coming (at most 5 s), and is started again on the mirror when it appears mid-talk; off: build 25 (any ESD 3000 script) (talk_sync.rs, melina_mirror.rs)"),
    ("melina_rearm_in_range", "a mirrored Melina's arm waits while this player is farther from her spot than the grace script's talk range, and in range a grace script that does not take the spawn request is left after 10 frames (the next one is tried); off: build 25 (2 s per script at any distance) (melina_mirror.rs)"),
    ("melina_anim_mirror", "the game whose grace talk has Melina sends each change of her animation while she stands (progress kind 75: id, talk id, line, ms into the line, the shared clock; at most 4 a second); the mirror plays ids of her talk set (20000-20099, 30000-30099) on its own Melina with the game's own event animation request (0x14043B020, the ForceAnimationPlayback path) from her grace talk's update; ids more than 1 s late are dropped; a hide puts 30000 back first; off: build 26 (her mirror stands idle) (melina_mirror.rs)"),
    ("dismount_waits", "a remote rider's dismount start whose block words disagree with its horse's is unlinked only after 1 s (its jump-off plays) unless the copy really flips; off: build 25 (unlinked at once, 75-84 ms in) (horse_watch.rs)"),
    ("mount_after_horse", "retired in build 29: the mount runs through the game's own receive once the horse is awake (mount_real_branch)"),
    ("rider_no_snap", "a remote rider in the saddle of an active horse copy is hung on it by the game every frame; its own chase gets a time base of 1.9 s, so it does not pull the rider off in between; this game's own horse goes out every frame while it carries this player; off: build 25 (the rider chases its own messages and snaps; the own horse at the game's pace) (partner_motion.rs, enemy_sync.rs)"),
    ("spectate_ammo", "while spectating, the HUD's ammo element shows the watched player's two ammo slots (items message version 2, the game's own descriptor builder and slot formatter), hidden when it shows none or its game sends version 1; off: the spectator's own ammo (build 25) (spectate_items.rs)"),
    ("spectate_swap_highlight", "while spectating, a watched slot whose item changed (the same watched character and sending game) plays the game's own swap flash: its swapped slot formatter call gets select byte 1 once (stored at slot +0x143: 'Normal' on the slot's Flash clip) and every other swapped call of the four slots gets 0 (the spectator's own d-pad flash masked); a flash that does not read back 1 -> the slot shows empty for 6 frames, then the new item; off: build 26 (a watched swap just replaces the item) (spectate_items.rs)"),
    ("title_leave", "a quit to the title (or the desktop) leaves the co-op session the game's own way first: a map exit the system menu asked for lets its leave through stay_connected (the goodbye and the side channel follow), and a suppressed leave whose map step is gone with no new one for 1.5 s leaves then (the game's leave let through, its P2P links closed); every warp stays connected; off: build 26 (the leave suppressed at every map exit, the title included) (stay_connected.rs, join_speed.rs)"),
    ("parry_two_requests", "a guest's parry claim carries the reaction its own game's parry block asked for on its copy of the enemy (claim2, sent only when every other game offers it), and the enemy's owner uses that parried reaction over its own after its slot-7 request when the two differ; every vanilla parry logs its reaction trace (pending after slot 9 and slot 7, the next animation, the parry count on that enemy); off: build 26 (the owner's own reaction, claim1 words) (parry_sole.rs, claim_watch.rs, combat_watch.rs)"),
    ("cutscene_start_stall", "a guest's scene that plays but never started (the manager at 0x491 / 0x495, never 0x8f / 0xa3) is closed through the scene's own abort flag (CSRemoIns +0xBC bit 0x2, which its Init, Play_Init, Play_WaitSoundRes and Play_Wait steps test) 1.5 s after the host's scene ended or 4 s after the play request, with one message; a scene that did start is never closed, but its finish stops waiting for the host's end after 10 s; the host never runs it; off: build 26 (a stalled start waits for the game) (cutscene_watch.rs)"),
    ("trip_home_watch", "a load sitting after Cleanup (step 19) with no MsbLoad for 5 s writes a probe line a second (at most 30: the run machine, the cutscene, the map exit, the lobby) and after 10 s tells the player once to close the game (nothing is lost); off: build 26 (a stalled trip home is silent) (join_speed.rs)"),
    ("scene_busy_pause", "a guest whose scene is still busy 1 s after the host's scene ended sends a busy word (progress kind 77) once a second; the host stops forcing the fast enemy 0x04 while a word is under 2 s old, for at most 10 s a stretch; off: build 26 (the host sends at full rate to a guest in a scene) (cutscene_watch.rs, enemy_sync.rs)"),
    ("horse_origin_fix", "retired in build 29: the horse copy's own origin is corrected from its rider's messages (horse_anchor)"),
    ("whistle_after_share", "when Melina's acceptance gives this game the whistle in the world (not in a load), the player is told once a session that Torrent answers after the next rest or travel (the step a load supplies was not found: PORT item 176); every whistle use is logged with its outcome; off: build 26 (the whistle given, nothing said) (flag_sync/melina_share.rs, horse_watch.rs)"),
    ("crit_hit_no_release", "another player's opened hit on an enemy thrown in a crit (throw state 4 or 6) has its damage struct's release byte (+0x24) set to 0 in the gate, so the real apply never hands it to the enemy's throw module (which would end the throw: the enemy got up 0.65 s early); HP damage and everything else stay; off: build 26 (an opened hit may release the throw) (features/crit_coop.rs)"),
    ("melina_face_here", "a mirrored Melina keeps the sender's spot and is turned toward this game's player (yaw = the bearing from her spot to this player - 180 deg, the game's convention); this player under 0.6 m from her spot: the game's own pick's yaw; off: build 26 (the mirror keeps the sender's yaw: she faces the other player) (melina_mirror.rs)"),
    ("spectate_pouch", "the watched game sends its pouch (four pouch slots and whether its pouch button is held: progress kind 76, the items family's version 3; kind 28 unchanged) on a new watch, a change and once a second while held; while spectating, the HUD's pouch panel opens with that hold and shows those four items (the game's own panel byte hud+0xC0 written after the HUD step, the game's own slot formatter), so the spectator's own pouch button opens nothing then; no pouch message (a build 26 game): the panel stays closed; off: build 26 (no pouch sent; the spectator's own pouch with its own button) (spectate_items.rs)"),
    ("send_budget", "a session this game creates or joins may have more message chunks in flight to one partner (the game's 256; at the next one it closes that partner, and a world reset sends about 330 at once): 1228 for 6 players with a larger shared pool, or half the game's own pool when its network heap has no room; read when a session is made; off: the game's 256 (send_budget.rs)"),
    ("reset_fast_tick", "from a world reset until 3 s after it the session's network thread sleeps 8 ms per tick, also when the session is not settled yet (needs quick_net_tick); off: build 27 (8 ms only after 10 settled seconds) (net_watch.rs)"),
    ("recv_pool_large", "a session this game creates or joins gets 4096 chunks in the receive pool of each connection when the game's network heap has the room; read when a session is made; off: the game's 2048 (send_budget.rs)"),
    ("kept_guest_prompts", "the button lock the game puts on a player it is about to send home goes when this game stays: on a guest that stays after a boss kill, and at home; after a return or a join in place the event proxy is put as a load leaves it, and the helper's departure does not run on a guest that stays; off: build 27 (the lock stays until a load) (leave_lock.rs, boss_clear.rs)"),
    ("role_reward_veto", "a guest does not get the helper's own reward for a boss (its role's item lot, a Rune Arc): it gets the host's rewards through their copies; off: build 27 (both) (leave_lock.rs, flag_sync.rs)"),
    ("temp_flags_follow_map", "on a guest a map's temporary flags (thousands digit 2, 3 or 5) are on only while that map is loaded here: an 'on' from the host for a map it stands in and this game has not loaded is refused, a map that is left is swept, all unloaded ones at a load's end, and a map that loads takes the host's; off: build 27 (they stay until a followed reset) (temp_life.rs, flag_sync.rs, world_mirror.rs)"),
    ("party_place", "where a world script asks for the player's place, any member's living body counts: 'inside' is yes when anyone is, 'outside' only when everybody is; for scripts that run in the host's world alone (gates, ambushes, invasions) on the host, and for 'everyone out' on every game; a script that acts on the walker itself (an item, a message, a scene, an effect) stays that player's; off: only recognised boss starts count a guest (boss_start_any_player) (party_view.rs)"),
    ("guest_own_type", "a guest's own character type is told to a script that asks for the host and a phantom alike (an enemy's wake-up, an ambush), so a guest wakes them by walking in, and a lever that asks for the world's owner works for a guest; off: build 27 (the guest's own type 1 reads 'no' everywhere) (solo_rules.rs, party_view.rs)"),
    ("networked_flags_now", "a map-block flag an event script sets as networked, on or off, whose kind the game's own sync does not carry, is sent to the other games at the change (not in the 10 s after a load or a reset; an NPC's step stays one step); off: build 27 (such a flag is sent 20 s after it came on, never off) (flag_sync.rs)"),
    ("held_host_alive", "while the host lies dead and a guest fights on, a boss's next step that would end or wait for a dead host (Maliketh's and Rykard's second phase, Radahn's defeat) reads the host alive and at full HP, and one with its own branch for a host dead inside the arena (Godrick's phase) reads it inside, until its death is let go; off: such steps wait for a living host, as in build 27 (party_view.rs)"),
    ("fight_entered_step", "a guest that is inside a started boss fight, however it got in, gets the 'entered' flag its own fog script sets after the walk by the button: its game then marks it (effect 4260: 20 bosses, Godrick among them, see marked visitors only), plays the boss music and takes the scripts' visitor branches; the flag goes when it dies or is left over, and is never shared; off: a guest let in first is never marked by its own game (fight_mark.rs)"),
    ("fight_copy_mark", "on the game that runs a boss which sees marked players only, another player's copy inside the fight that lacks the mark for 1 s gets it by the game's own apply, at most three times a copy; off: a copy that lost the mark stays without it (fight_mark.rs)"),
    ("scene_net_drain", "while a scene plays on a guest and its game has stopped reading them, the host's state messages (0x01, 0x04) are read away with the game's own poll, and of its effect messages (0x24, 0x26) the last of each is kept and handed to the game's next own read; off: they wait in the receive pool, which a long scene can fill (the link closes) (scene_drain.rs)"),
    ("rest_lock_guard", "in a session the event that turned flag 9001 on (a rest scene runs; the grace menu and standing up wait for it) is known: no world reset runs before it has cleared it, a 9001 whose event ended early or was restarted is cleared after 1 s, and a stored scene wait whose event waits no more is emptied; off: build 27 (a reset inside a rest scene can leave a player sitting) (rest_lock.rs)"),
    ("mount_real_branch", "a partner's mount read while its horse copy is asleep here is kept, the 'was already riding' pair the game stored for it is cleared before the horse can wake, the horse gets the permission it waits for from this game, and the mount then runs through the game's own receive: the jump-on plays; a partner who was riding already when this game loaded is seated by the game (its game sends its ride again, also from the saddle); a mount this game shows already is not played twice; a jump-on with no finish for 3 s is finished; off: build 27 (the partner sits on the horse at once; one who rides already floats) (horse_watch.rs)"),
    ("horse_no_jump", "a partner's horse copy that somebody is on closes the distance to its last message at 22 m/s at most and never jumps (over 10 m it still does), with a floor of three frames; every other enemy copy keeps the jump distance the game has at its own message rate; off: build 27 (a two-frame floor, 16 m/s: a gallop jumps at one late message) (partner_motion.rs)"),
    ("horse_anchor", "while a partner rides, the place its own messages give and the place of the pair here are compared: a horse copy made mid-world starts with a wrong origin, and the difference is added to that origin once (over 3 m, three looks that agree); off: build 27 (such a pair can stand 150 m from its real place) (horse_watch.rs)"),
    ("guest_script_rewards", "a named enemy's or field boss's script that waited for the death and then asks 'is this my world' gives its item lot on the guest's game too (each such lot has an item flag, so a character gets it once, whoever is first, and the host gets its copy wherever it is); the 'dead' flag goes to the host with it; off: build 27 (only the host's copy of the script gives it: nobody gets it when the host has not loaded the map) (guest_alone.rs)"),
    ("owner_table_release", "the host's table of map owners (room for 128) loses an entry that neither this game nor any member has loaded for 10 s, by the game's own call at an unload; off: build 27 (a claimed entry stays until the session ends) (guest_alone.rs)"),
    ("guest_alone_watch", "log only: the host names the map blocks only a guest has loaded, the guest the host-only scripts that ended in each map it had; off: no lines (guest_alone.rs)"),
    ("guest_hand_waits", "on a guest, a script that waits for this player's own hit, gesture or spell (hidden walls, seals, statues, spell spots) counts it, and the rise puzzles' beasts can be hit; on the host, being lost to the last boss's grab does not make him untouchable while another player stands; off: build 27 (only the host's hit or gesture counts) (hand_waits.rs)"),
    ("story_flags_kept", "boss-story and quest flags that also release a shop's wares are shared, mirrored and written home like the rest of the story; a flag a talk sets, an NPC's quest flag and a boss's story flag are never taken for temporary; a gesture's or tutorial's flag stays with the player who got it; an item handed to a merchant (bell bearing, scroll, prayer book) counts for the player who handed it over, in its own world too; off: builds 23-28 (flag_sync.rs)"),
    ("guest_random_waits", "a script's random wait counts on a guest too, so an ambush comes while the host is elsewhere; off: it ends only with the host's (3 patches, guest_body.rs)"),
    ("guest_team_as_host", "a guest's body is on the team of the world's owner on every game: hostile NPCs fight it and it can hit them; taken when a body is made or its type is set; off: the game's team for a helper, nobody to them (guest_body.rs)"),
    ("story_flag_repair", "in this character's own world, outside a session, 10 s after a load: a boss that is down but whose story flag is off (builds 23-28 kept 27 such flags out of a guest's own world) gets that flag; never for a new character, never where a scene or a second reward would follow, never turned off; off: the flags stay as they are (flag_sync/story_repair.rs)"),
];

static LIVE_ON: [AtomicBool; 262] = [
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(false) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(false) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(false) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(false) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(false) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(false) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(false) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(false) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
    const { AtomicBool::new(true) },
];
/// The defaults' stamp in the live switch file; bump it whenever a switch's default changes, so every install's file
/// is rewritten from the new defaults (nobody edits it by hand on a friend's PC).
const LIVE_FILE_STAMP: &str = "[defaults 2026-12-28o]";
static LIVE_TICKS: AtomicU32 = AtomicU32::new(0);
/// The co-op modules (travel ... coop_messages) were installed: their per-frame ticks may run. Without it (a config
/// with `gameplay.solo_rules` off) their image base is 0 and a tick would read `0 + offset` (run 48: the second PC
/// crashed 1 s after every start).
static MODULES_INSTALLED: AtomicBool = AtomicBool::new(false);

/// Whether solo_rules installed the co-op modules (gates their ticks in the session-actions feature).
pub fn modules_installed() -> bool {
    MODULES_INSTALLED.load(Ordering::Relaxed)
}
static LIVE_TEXT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
/// Byte patches under a switch: (switch, site, on bytes, off bytes).
type LivePatch = (usize, usize, Vec<u8>, Vec<u8>);
static LIVE_PATCHES: std::sync::Mutex<Vec<LivePatch>> = std::sync::Mutex::new(Vec::new());

/// Live switch `boss_rules` (for boss_rules.rs, flag_sync.rs).
pub fn live_boss_rules() -> bool {
    live(Live::BossRules)
}

/// Live switch `own_pickups` (for items_both.rs).
pub fn live_own_pickups() -> bool {
    live(Live::OwnPickups)
}

/// Live switch `quiet_items` (for items_both.rs, flag_sync.rs).
pub fn live_quiet_items() -> bool {
    live(Live::QuietItems)
}

/// Live switch `death_hold` (for boss_rules.rs).
pub fn live_death_hold() -> bool {
    live(Live::DeathHold)
}

/// Live switch `spectate_hud` (for spectate_hud.rs).
pub fn live_spectate_hud() -> bool {
    live(Live::SpectateHud)
}

/// Live switch `reload_at_host` (for respawn_target.rs, boss_rules.rs).
pub fn live_reload_at_host() -> bool {
    live(Live::ReloadAtHost)
}

/// Live switch `follow_host_warps` (for travel.rs).
pub fn live_follow_host_warps() -> bool {
    live(Live::FollowHostWarps)
}

/// Live switch `follow_host_moves` (for follow_host.rs).
pub fn live_follow_host_moves() -> bool {
    live(Live::FollowHostMoves)
}

/// Live switch `respawn_near_living` (for follow_host.rs, respawn_target.rs, boss_rules.rs).
pub fn live_respawn_near_living() -> bool {
    live(Live::RespawnNearLiving)
}

/// Live switch `world_changes` (docs/WORLD-CHANGES-PLAN.md).
pub fn live_world_changes() -> bool {
    live(Live::WorldChanges)
}

/// Live switch `guest_drops` (flag_sync.rs).
pub fn live_guest_drops() -> bool {
    live(Live::GuestDrops)
}

/// Live switch `npc_steps` (flag_sync.rs).
pub fn live_npc_steps() -> bool {
    live(Live::NpcSteps)
}

/// Live switch `handins_together` (flag_sync.rs).
pub fn live_handins_together() -> bool {
    live(Live::HandinsTogether)
}

/// Live switch `story_choices` (flag_sync.rs, risk P4).
pub fn live_story_choices() -> bool {
    live(Live::StoryChoices)
}

/// Live switch `spectate_items` (for spectate_items.rs).
pub fn live_spectate_items() -> bool {
    live(Live::SpectateItems)
}

/// Live switch `boss_spectate` (for boss_rules.rs).
pub fn live_boss_spectate() -> bool {
    live(Live::BossSpectate)
}

/// Live switch `quick_net_tick` (for net_watch.rs).
pub fn live_quick_net_tick() -> bool {
    live(Live::QuickNetTick)
}

/// Live switch `guest_instant_lighting` (for join_speed.rs's blend hook).
pub fn live_guest_instant_lighting() -> bool {
    live(Live::GuestInstantLighting)
}

/// Live switch `quick_horse_wait` (for join_speed.rs).
pub fn live_quick_horse_wait() -> bool {
    live(Live::QuickHorseWait)
}

/// Live switch `instant_join` (for instant_join.rs).
pub fn live_instant_join() -> bool {
    live(Live::InstantJoin)
}

/// Live switch `reentry_reads_all` (for join_speed.rs).
pub fn live_reentry_reads_all() -> bool {
    live(Live::ReentryReadsAll)
}

/// Live switch `remote_horse_summon` (for horse_watch.rs).
pub fn live_remote_horse_summon() -> bool {
    live(Live::RemoteHorseSummon)
}

/// Live switch `show_players` (for show_players.rs).
pub fn live_show_players() -> bool {
    live(Live::ShowPlayers)
}

/// Live switch `quick_lod_wait` (for join_speed.rs).
pub fn live_quick_lod_wait() -> bool {
    live(Live::QuickLodWait)
}

/// Live switch `quick_tex_wait` (for join_speed.rs).
pub fn live_quick_tex_wait() -> bool {
    live(Live::QuickTexWait)
}

/// Live switch `quick_world_sync` (for join_speed.rs).
pub fn live_quick_world_sync() -> bool {
    live(Live::QuickWorldSync)
}

/// Live switch `guest_end_place` (for grace_watch.rs).
pub fn live_guest_end_place() -> bool {
    live(Live::GuestEndPlace)
}

/// Live switch `guest_last_grace` (for grace_watch.rs).
pub fn live_guest_last_grace() -> bool {
    live(Live::GuestLastGrace)
}

/// Live switch `prompt_icons` (for travel.rs).
pub fn live_prompt_icons() -> bool {
    live(Live::PromptIcons)
}

/// Live switch `fast_sync` (for partner_motion.rs).
pub fn live_fast_sync() -> bool {
    live(Live::FastSync)
}

/// Live switch `partner_full_update` (for partner_motion.rs).
pub fn live_partner_full_update() -> bool {
    live(Live::PartnerFullUpdate)
}

/// Live switch `net_watch` (for net_watch.rs).
pub fn live_net_watch() -> bool {
    live(Live::NetWatch)
}

/// Live switch `talk_sync` (for talk_sync.rs).
pub fn live_talk_sync() -> bool {
    live(Live::TalkSync)
}

/// Live switch `cutscene_watch` (for cutscene_watch.rs).
pub fn live_cutscene_watch() -> bool {
    live(Live::CutsceneWatch)
}

/// Live switch `npc_item_gifts` (for flag_sync.rs).
pub fn live_npc_item_gifts() -> bool {
    live(Live::NpcItemGifts)
}

/// Live switch `story_flags` (for flag_sync.rs).
pub fn live_story_flags() -> bool {
    live(Live::StoryFlags)
}

/// Live switch `world_flags` (for flag_sync.rs).
pub fn live_world_flags() -> bool {
    live(Live::WorldFlags)
}

/// Live switch `rebuild_players` (for rebuild_players.rs).
pub fn live_rebuild_players() -> bool {
    live(Live::RebuildPlayers)
}

/// Live switch `follow_travel` (for travel.rs).
pub fn live_follow_travel() -> bool {
    live(Live::FollowTravel)
}

/// Live switch `hide_coop_messages` (for coop_messages.rs).
pub fn live_hide_coop_messages() -> bool {
    live(Live::HideCoopMessages)
}

/// Live switch `flag_sync` (for flag_sync.rs).
pub fn live_session_items() -> bool {
    live(Live::SessionItems)
}

pub fn live_grace_map() -> bool {
    live(Live::GraceMap)
}

pub fn live_items_both() -> bool {
    live(Live::ItemsBoth)
}

pub fn live_flag_sync() -> bool {
    live(Live::FlagSync)
}

/// Live switch `build_warning` (for build_info.rs): the on-screen build mismatch notice.
pub fn live_build_warning() -> bool {
    live(Live::BuildWarning)
}

/// Live switch `log_privacy` (for logger.rs, forward.rs, privacy.rs).
pub fn live_log_privacy() -> bool {
    live(Live::LogPrivacy)
}

/// Live switch `pad_glyphs` (for pad_glyphs.rs): PlayStation button pictures in the game's prompts.
pub fn live_pad_glyphs() -> bool {
    live(Live::PadGlyphs)
}

/// Live switch `pad_menu_entries` (for pad_glyphs.rs): the two extra entries in the game's prompt-device row.
pub fn live_pad_menu_entries() -> bool {
    live(Live::PadMenuEntries)
}

/// Live switch `pad_picture_probe` (for pad_glyphs.rs): the log-only controller picture probe.
pub fn live_pad_picture_probe() -> bool {
    live(Live::PadPictureProbe)
}

/// Live switch `fight_needs_boss_here` (boss_rules.rs, follow_host.rs, grace_watch.rs): a boss fight counts only while
/// a bar's boss is in this player's own area; a dead player held through a move inside a fight respawns next to the
/// moved player once its fight is over; a player at 0 HP never sends its place as alive.
pub fn live_fight_needs_boss_here() -> bool {
    live(Live::FightNeedsBossHere)
}

/// Live switch `spectate_camera_guard` (boss_rules.rs): a camera override left on a living, unheld player is cleared.
pub fn live_spectate_camera_guard() -> bool {
    live(Live::SpectateCameraGuard)
}

/// Live switch `draw_watch` (draw_watch.rs): log only, the asset / effect / map part / ObjAct state instructions the
/// world's scripts run.
pub fn live_draw_watch() -> bool {
    live(Live::DrawWatch)
}

/// Live switch `objact_watch` (objact_watch.rs, flag_sync.rs): log only, the ObjAct door prompt and door uses.
pub fn live_objact_watch() -> bool {
    live(Live::ObjactWatch)
}

/// Live switch `door_watch` (door_watch.rs): log only, the script action-button regions. Off: its hooks only call the
/// original.
pub fn live_door_watch() -> bool {
    live(Live::DoorWatch)
}

/// Live switch `wall_watch` (wall_watch.rs): log only, the asset manager's multiplay mode and its multiplayer-only
/// assets.
pub fn live_wall_watch() -> bool {
    live(Live::WallWatch)
}

/// Live switch `script_watch` (solo_rules.rs, door_watch.rs): log only, the condition and script dump blind spots
/// of build 19 closed. Off: the logging of build 19.
pub fn live_script_watch() -> bool {
    live(Live::ScriptWatch)
}

/// Live switch `no_multiplay_walls` (solo_feel.rs, docs/plans/2026-12-05/03-white-walls.md): the asset manager's
/// multiplay mode is 1 only in a Colosseum match, so the multiplayer-only walls stay down in a session. Off: the
/// game's mode decision as shipped. The patch also skips the area-multiplay answer (the predicate 0x1409FAAB0 has its
/// own player-count arm, so it cannot be kept); alone that arm is already 0 while `solo_items_spells` is on.
pub fn live_no_multiplay_walls() -> bool {
    live(Live::NoMultiplayWalls)
}

/// Live switch `reset_after_cutscene` (docs/plans/2026-12-05b/01-cutscene-end-black-screen.md F1): a world reset seen
/// while this game's cutscene plays, a load runs or a map exit runs waits until the scene has been over 1 s (dropped if
/// this game loaded meanwhile). Off: resets run the moment they are seen, as in build 20.
pub fn live_reset_after_cutscene() -> bool {
    live(Live::ResetAfterCutscene)
}

/// Live switch `epilog_bound` (cutscene_watch.rs, spec 01 F2): a cutscene end wait is closed by the rules R1-R4. Off: no
/// end wait is ever closed by the mod and the host sends no scene-end word.
pub fn live_epilog_bound() -> bool {
    live(Live::EpilogBound)
}

/// Live switch `fade_rescue_alone` (cutscene_watch.rs, spec 01 F3): the black-screen rescue also works out of a
/// session. Off: it needs a session, as in build 20.
pub fn live_fade_rescue_alone() -> bool {
    live(Live::FadeRescueAlone)
}

/// Live switch `epilog_watch` (cutscene_watch.rs, spec 01): log only, the end wait's inputs, each end wait's length and
/// how it ended, a trip home that does not finish.
pub fn live_epilog_watch() -> bool {
    live(Live::EpilogWatch)
}

/// Live switch `recv_pool_watch` (net_watch.rs, spec 01): log only, the network library closing a connection for an
/// empty receive pool.
pub fn live_recv_pool_watch() -> bool {
    live(Live::RecvPoolWatch)
}

/// Live switch `guest_objacts` (guest_objacts.rs, docs/plans/2026-12-05b/02-guest-door-prompts.md): on the guest's game
/// only, in memory only, the ActionButtonParam rows gated by flag 201 ("in another player's world") are opened. Off: no
/// row is changed; rows changed before are put back.
pub fn live_guest_objacts() -> bool {
    live(Live::GuestObjacts)
}

/// Live switch `scripted_loss_ends_fight` (boss_rules.rs, docs/plans/2026-12-05b/03-scripted-loss-return.md): a living
/// player's fight mark drops at once when it stands outside the area of a scripted loss's boss (the Grafted Scion's
/// move), with a place sent on the next tick; a held death's quiet release waits until this game's cutscene has been
/// off 1 s. Off: build 20 (the 15 s tail, a release on the first frame with no cutscene, no early place).
pub fn live_scripted_loss_ends_fight() -> bool {
    live(Live::ScriptedLossEndsFight)
}

/// Live switch `spectate_at_death_end` (boss_rules.rs, docs/plans/2026-12-05b/04-spectate-at-death-end.md): a held
/// death spectates the living player on the first frame after the game's death mark (its first death step, the end of
/// the death animation). Off: build 20's 4 s after the mark. The timing lines and the camera probe write either way.
pub fn live_spectate_at_death_end() -> bool {
    live(Live::SpectateAtDeathEnd)
}

/// Live switch `melina_watch` (docs/plans/2026-12-05b/05-melina-torrent-probes.md): log only. Every direct item give
/// with its caller (flag_sync.rs), the cutscene event instruction's arguments and the guest's wait slot around each
/// 0x68 read (cutscene_watch.rs), event 950's full script dump (door_watch.rs), its verdicts at each restart
/// ([`STORY_REST_WATCH`]), this game's Melina flags at each of its cutscene messages (flag_sync.rs), and the talk
/// scripts behind Melina's flags (talk_sync.rs); build 22 (docs/plans/2026-12-06/06-melina-shared-outcome.md Part A):
/// the grace talk object (WorldTalkMan +0x9350) polled while Melina is near, and Melina's spawn (talk command 128),
/// dismiss (129) and talk starts outside the update hook (talk_sync.rs). Off: none of those lines (build 20).
pub fn live_melina_watch() -> bool {
    live(Live::MelinaWatch)
}

/// Live switch `talk_once` (talk_sync.rs, docs/plans/2026-12-05b/06-session-side-fixes.md item 2): a listener starts the
/// same (base talk id, line) of the same NPC (talk ESD, block) at most once in 0.5 s, whichever talk script reports it;
/// a skipped repeat is logged. Off: build 20's start on every report (the line with the script's address stays).
pub fn live_talk_once() -> bool {
    live(Live::TalkOnce)
}

/// Live switch `forward_priority` (forward.rs, docs/plans/2026-12-05b/06-session-side-fixes.md item 3): the guest's
/// forwarded log leaves out the probe lines and the periodic network lines, sends boss, session, cutscene and door lines
/// (and every warning) first, and starts each line with the guest's UTC time. Off: build 20's forwarding.
pub fn live_forward_priority() -> bool {
    live(Live::ForwardPriority)
}

/// Live switch `revive_players` (revive_players.rs, docs/plans/2026-12-06/02-revive-remote-players.md): another player
/// who died and came back inside the session is drawn again on this game: once its game said it finished its load after
/// the death, its copy's death fade (tint alphas, death-done latch, death flag, the fade-out slot) is undone in place, in the
/// game's own restore order. Off: no writes, only the "would revive" lines (build 21's picture: the copy stays
/// invisible and frozen until this game reloads).
pub fn live_revive_players() -> bool {
    live(Live::RevivePlayers)
}

/// Live switch `horse_origin_probe` (horse_watch.rs, docs/plans/2026-12-06/03-horse-after-join-probe.md): log only;
/// each remote horse's block and origin fields (with its rider's and this game's own player's and horse's) at its first
/// sight in each load with the copy's creation context, the same fields around the summon and at 0.1 / 0.25 / 0.5 / 2 /
/// 5 s, `far` against the rider's place at the summon, the sync timers, header dumps, block changes and a horse going
/// inactive again while its rider rides. Off: none of these lines and the checks back at 0.5 / 2 / 5 s (build 21).
pub fn live_horse_origin_probe() -> bool {
    live(Live::HorseOriginProbe)
}

/// Live switch `smooth_partner` (partner_motion.rs, docs/plans/2026-12-06/04-smooth-partner-movement.md): the game's chase
/// of another player's character uses at least two frames of this game's frame time as its time base at each applied
/// update (the manipulator's +0x148, floored on entry to the apply `0x1403D62B0`), so updates at 60 a second no longer
/// stop and double-step. Off: the game's own time base (build 21).
pub fn live_smooth_partner() -> bool {
    live(Live::SmoothPartner)
}

/// Live switch `smooth_partner_more` (partner_motion.rs): with `smooth_partner` on, three frames instead of two (a little
/// more lag, smoother on a jittery link; in the chase model it also ends Torrent's snaps at 13 m/s). Off (the default):
/// two frames.
pub fn live_smooth_partner_more() -> bool {
    live(Live::SmoothPartnerMore)
}

/// Live switch `debuff_skip_scripted_loss` (features/death_debuffs.rs, docs/plans/2026-12-06/05-stamina-death-debuff.md):
/// a confirmed death in a scripted loss's map (boss_rules' `SCRIPTED_LOSS_BLOCKS`, the Grafted Scion) gives no death
/// debuff, on either game (the world owner is held at 1 HP there; a guest really reaches 0 HP). Off: build 21 (it
/// counts).
pub fn live_debuff_skip_scripted_loss() -> bool {
    live(Live::DebuffSkipScriptedLoss)
}

/// Live switch `emaciation_tenth` (features/death_debuffs.rs, spec 05): Emaciation's stamina delta is a tenth of the base
/// regen (-5 of 45/s), floored at -22 at any intensity, and every debuff row's other stamina fields are neutral before
/// the overlay (change rate 0, change point 0, consume rate 1, guard stamina fields copied from row 6860). Off: build
/// 21's -30 / -300 and the row's other stamina fields as the game loaded them (saved at our first write). A flip while
/// tiers are on rewrites and re-applies the active rows at once.
pub fn live_emaciation_tenth() -> bool {
    live(Live::EmaciationTenth)
}

/// Live switch `stamina_watch` (stamina_watch.rs, diag.rs, the event SpEffect log here; spec 05), log only: the local
/// player's stamina-changing effects at each load end and in every periodic diag block, the measured regen rate (at
/// most every 10 s), and the event SpEffect log per (effect, entity) with 60 s count lines (1000 lines at most, one cap
/// line). Off: none of those; the event SpEffect log goes back to build 21's silent 600-line cap.
pub fn live_stamina_watch() -> bool {
    live(Live::StaminaWatch)
}

/// Live switch `debuff_messages` (features/death_debuffs.rs, spec 05 review): the death debuff messages ("Afflicted by
/// ...", "Your afflictions deepen", "Afflictions cleansed") also go through `coop_messages::show`, the game's own
/// message line (the overlay toast is off on both PCs). Off: the overlay toast only, as in build 21.
pub fn live_debuff_messages() -> bool {
    live(Live::DebuffMessages)
}

/// Live switch `melina_share` (flag_sync/melina_share.rs, docs/plans/2026-12-06/06-melina-shared-outcome.md): the host's
/// acceptance of Melina's offer goes to the guests as one bundle (the meeting and acceptance flags 951, 953, 4680, 4681
/// and the whistle), which a guest writes into its own save whole, the whistle first and once (kept in
/// `pending-melina.txt` until done, also across a restart); a guest's own acceptance in another's world stays its own and
/// is kept whole in its own save (with [`live_melina_share_guest_first`] also sent to the host); the grace conversation
/// flags (4651-4656, 4698, 9000, 9001, 9020, 9021) are never shared (the transient seed, chosen when the learned list is
/// first read); a gift copy of a lot whose flag this save already has is skipped. Off: build 21 (the whistle as a gift
/// copy, no bundle, the old seed, no double guard).
pub fn live_melina_share() -> bool {
    live(Live::MelinaShare)
}

/// Live switch `boss_talk_local` (talk_sync.rs, docs/plans/2026-12-06/07-boss-talk-and-echo.md A): a talk whose owner
/// (talk instance +0x40) is a boss of this fight is never reported to the other game, and a report of a talk whose NPC
/// here is the boss's is not played. Off: build 21's relay of boss lines like a conversation.
pub fn live_boss_talk_local() -> bool {
    live(Live::BossTalkLocal)
}

/// Live switch `talk_no_echo` (talk_sync.rs, spec 2026-12-06/07 B and C): a report of a line this game plays (or played
/// within 20 s) itself is absorbed, not answered; a listened line is started once (at most 2 retries when it never
/// plays) and never again after it ended; a replay whose entry expired is not reported. Off: build 21's echo, restart
/// and expiry behaviour.
pub fn live_talk_no_echo() -> bool {
    live(Live::TalkNoEcho)
}

/// Live switch `boss_death_line_quiet` (talk_sync.rs, spec 2026-12-06/07 D): a boss talk this game's player's death
/// starts (within 3 s of its 0 HP) is ended at once while another player still fights; in a wipe the last death keeps
/// it. Off: the dying player hears its own boss kill line.
pub fn live_boss_death_line_quiet() -> bool {
    live(Live::BossDeathLineQuiet)
}

/// Live switch `talk_watch` (talk_sync.rs, solo_rules.rs, spec 2026-12-06/07 probes), log only: each talk report sent
/// or received with the own record's and the entry's state, the boss classification, boss scripts' talk questions, the
/// time a relayed talk start takes.
pub fn live_talk_watch() -> bool {
    live(Live::TalkWatch)
}

/// Live switch `sign_watch` (sign_watch.rs, flag_sync.rs, docs/plans/2026-12-06/09-summon-signs-probe.md): log only.
/// Each NPC summon sign this game's scripts place (2003[25]: event, NPC, region, flags, the sign count before and
/// after), each summon from a sign (its caller: the touch or the add-time path, the sign type, NPC or not, the party
/// count against the session limit, the outcome) and every edge of the signs' summon and dismiss flags (this game or
/// the other). Off in the switch file at start: no probe line; the add and the summon are still hooked when
/// `guest_npc_signs` is on at start (build 24: they act for the gold signs), nothing when both are off; switched off
/// later: no lines (build 21).
pub fn live_sign_watch() -> bool {
    live(Live::SignWatch)
}

/// Live switch `quick_wanted_reply` (join_speed.rs, net_trace.rs, docs/plans/2026-12-06/10-torrent-ready-sooner.md):
/// when this game reads another game's wanted-characters list (0x16), its own reply (0x17, the character handshake for
/// the characters this game owns) is made due at once (CSSessionManager +0x1D4 = 3.0, at most every 0.25 s) instead of
/// on its 3 s timer. Off: build 21's reply on the game's own cadence.
pub fn live_quick_wanted_reply() -> bool {
    live(Live::QuickWantedReply)
}

/// Live switch `horse_sync_nudge` (horse_watch.rs, docs/plans/2026-12-06/10-torrent-ready-sooner.md): a remote horse
/// this game summoned that is still not active while its rider mounts has this game's character sync made due again
/// when its block changes and at 0.5 s and 2 s (for at most 10 s); never a re-summon, never a forced readiness. Off:
/// build 21's single ask at the summon.
pub fn live_horse_sync_nudge() -> bool {
    live(Live::HorseSyncNudge)
}

/// Live switch `spectate_skill` (spectate_items.rs, docs/plans/2026-12-06/11-spectate-skill-box.md): while spectating,
/// the skill (Ash of War) box shows the watched player's skill, greyed and FP-marked as on their screen: its game sends
/// its own box (id and two bytes) and this game hands the id to the game's own lookup inside the HUD step; before its
/// first message the box is empty, never this player's own. Off: the box shows this player's own skill (build 21); the
/// message is still sent.
pub fn live_spectate_skill() -> bool {
    live(Live::SpectateSkill)
}

/// Live switch `no_grace_gift_copy` (flag_sync.rs, docs/plans/2026-12-06/13-session-side-fixes.md item 1): a give of the
/// grace menu's talk script (a Golden Seed's or a Sacred Tear's flask item) is not copied to the other players as an NPC's
/// gift, and its take is not a quest hand-in. Off: build 21 (the grace menu's gives are copied like an NPC's gift).
pub fn live_no_grace_gift_copy() -> bool {
    live(Live::NoGraceGiftCopy)
}

/// Live switch `os_check_budget` (door_watch.rs, docs/plans/2026-12-06/13-session-side-fixes.md item 2): the probes' memory
/// checks ask the OS at most once per 0.5 s; a probe that would have to ask more skips its line (or asks again on a later
/// frame). Not limited: `door_watch::readable_always` and `Known` asks. Off: build 21 (the OS is asked whenever the last
/// second's answers do not hold the address).
pub fn live_os_check_budget() -> bool {
    live(Live::OsCheckBudget)
}

/// Live switch `melina_share_guest_first` (flag_sync/melina_share.rs, docs/plans/2026-12-06/06-melina-shared-outcome.md
/// "Owner decision 2 reversed"; owner 2026-12-06: "the guest accepting melinas offer themselves, should accept it for
/// the host as well"): with `melina_share` on, a guest's own acceptance of Melina's offer in another's world is kept whole
/// in its own save as before AND sent to the host as one bundle (951, 953, 4680, 4681 and the whistle); the host takes it
/// into its own save by the pending path (the whistle first, then the flags; it waits while its own grace conversation
/// reads open, at most 180 s), its grace talk never gives a second whistle, and a take that gave it something is passed
/// on to its guests (its bundle and gift copy, as its own acceptance). Off: build 22 (a guest-first acceptance stays the
/// guest's own; a host ignores a guest's bundle).
pub fn live_melina_share_guest_first() -> bool {
    live(Live::MelinaShareGuestFirst)
}

/// Live switch `rejoin_watch` (docs/plans/2026-12-07b/01-rejoin-without-restart.md, PORT item 120; owner 2026-12-07: "Is
/// there a reason we are forced to restart to leave and rejoin or is there a way to fix this as well"): log only. The
/// join veto method's calls outside this mod's own join (session_probe.rs), the network container's cleanup and its two
/// establish handlers (entry hooks, installed at start only with the switch on), the old game link's ping after the side
/// channel's link ended, the side channel's full Steam state before a link's first send, on its first refused send and
/// at its end, and the sends after a goodbye (coop.rs, steam.rs). Changes nothing. Off: build 22's picture (none of
/// these lines; the three entry hooks are not installed when it is off at start).
pub fn live_rejoin_watch() -> bool {
    live(Live::RejoinWatch)
}

/// Live switch `boss_clear_stays` (boss_clear.rs, docs/plans/2026-12-07b/02-boss-clear-keeps-session.md): in a session a
/// guest's boss-clear return (`BlockClear2_3`: GameDataMan+0x8C, the respawn target, the go-home) does not run, and its
/// departure (`BlockClear_LeaveAction1`: event 4051, which fades the guest out on every other game) is not sent to the
/// other games (its own game's copy runs, as in build 22); its reward runs; a game drops a session member's departure
/// event 4051 at the read. Off: build 22 (the chain runs, only the go-home and the leaves are blocked); the `would skip`
/// / `would drop` lines are still written.
pub fn live_boss_clear_stays() -> bool {
    live(Live::BossClearStays)
}

/// Live switch `unread_guard` (net_watch.rs, same spec): a member's per-frame character sync (0x01), read steadily for 6 s,
/// unread for 3 s while its packets keep arriving and it is not loading gets a warning and one re-arm of its copy an
/// episode (show_players::rearm, at most 3 a member a session). Off: the warning only. The discard of old messages is
/// not built (R5 did not clear it; PORT item 121).
pub fn live_unread_guard() -> bool {
    live(Live::UnreadGuard)
}

/// Live switch `boss_clear_watch` (boss_clear.rs, net_trace.rs, same spec; log only): every 0x0e event in and out, and
/// for 30 s after a boss defeat the copies' draw state and read ages (host) or the helper-state fields and the popup
/// (guest), every second. Off: no samples; the 0x0e lines only with `net_watch`.
pub fn live_boss_clear_watch() -> bool {
    live(Live::BossClearWatch)
}

/// Live switch `death_restart_runs` (docs/plans/2026-12-07b/03-death-restart-never-skipped.md, PORT item 122; owner,
/// test 8: "it kept me in the death falling screen until i pressed return to desktop"): a death restart's go-home is
/// never skipped, whatever the HP reads (a charted death site, or this player's own death sequence in this load); a
/// death warp is not a living player's trip; respawn_target sends this player as dead while its own death restart is
/// pending and its go-home has run in this load (cross review: never for a bare HP-floor mark). Off: build 22 (HP > 0 in a session skips every go-home). The decision, watchdog and death-mark lines are
/// written either way.
pub fn live_death_restart_runs() -> bool {
    live(Live::DeathRestartRuns)
}

/// Live switch `death_move_follows` (same spec; owner decisions 6 and 7): the host's death restart in a scripted-loss
/// map with its own story move set is the story's move (follow_host reports it after the load: a living guest follows,
/// a held guest is released there); a guest's own death after the scripted-loss boss was beaten, with its own story move
/// set, is not held (it reloads at its new respawn point in the host's world and the host is told). Off: build 22 (the
/// host's death warp is not sent; such a guest is held until the host moves).
pub fn live_death_move_follows() -> bool {
    live(Live::DeathMoveFollows)
}

/// Live switch `hook_timing` (net_watch.rs, docs/plans/2026-12-07b/04-session-side-fixes.md item 1; log only): the hot
/// hooks (the world conditions 'character type', 'multiplay state', grace usable and the other logged conditions,
/// net_trace's per-member read and send, door_watch's OS memory asks) are timed per call, read once per frame; one line
/// per 2 s when a slot passes 2 ms or a frame of 250 ms or more happened, and the slow-frame line names the hooks' share
/// of each such frame. Off: build 22 (no clock read in those hooks, no timing lines).
pub fn live_hook_timing() -> bool {
    live(Live::HookTiming)
}

/// Live switch `veto_levers_own_calls` (session_probe.rs; cross review of the merged 2026-12-07b batch, planned fix A1 of
/// docs/plans/2026-12-07b/01-rejoin-without-restart.md; owner, test 8: "Is there a reason we are forced to restart to
/// leave and rejoin or is there a way to fix this as well"): the join veto hook runs its levers and sets its process
/// latch only with this mod's own join or create in flight, on the container it read right before the wrapper call.
/// Any other call (test 8's G2/G3: the game's own call about 119.5 s after the load) goes to the game untouched and
/// latches nothing, so the next F9 still lands the holder inside its own join. Off: build 22 (the first call of the
/// process, whoever made it, runs the levers and latches).
pub fn live_veto_levers_own_calls() -> bool {
    live(Live::VetoLeversOwnCalls)
}

/// Live switch `send_auto_restart` (steam.rs; cross review of the merged batch, planned fix C4 of the same spec): every
/// side-channel send carries `k_nSteamNetworkingSend_AutoRestartBrokenSession` (32) on top of reliable (8), so a
/// session to a friend that failed (test 8: opened by sends after a goodbye to a player who had quit, state 5) is
/// restarted by the next link's first send instead of refusing every send (EResult 35, "Couldn't reach your friend").
/// Off: build 22 (reliable only).
pub fn live_send_auto_restart() -> bool {
    live(Live::SendAutoRestart)
}

/// Live switch `join_rebuild` (session_probe.rs, docs/plans/2026-12-07b/05-rejoin-in-place-game.md A2-A4 and D, PORT
/// item 124; owner, test 8: "Is there a reason we are forced to restart to leave and rejoin or is there a way to fix
/// this as well"): the guest's join lands the socket holder in its own join call and reads it back (no holder: the
/// wrapper is not called, retried 3 s later); a holder the game released is rebuilt (standup step 6 only) once the old
/// session is gone, one the game built over ours is used, an invalid one is replaced (never read or called); a stuck
/// lobby waits per request; every request ends with a reason (`session_probe::last_join_end`) and nothing latches for
/// the process. Only differing join bytes refuse, with a version sentence. Off: build 23 (the veto latch and the
/// landed holder feed the gate, a block latches every later join, "Joining again needs a game restart.", the standup's
/// one-shot, the in-veto landing only).
pub fn live_join_rebuild() -> bool {
    live(Live::JoinRebuild)
}

/// Live switch `host_repair` (session_probe.rs, same spec B): the host's create driver never stops for a state it can
/// rebuild. A network container the game tore down or cleaned is repaired with the game's own cleanup and then the
/// first create's veto levers, at most 3 repairs in 2 minutes; failed creates back off 10, 30, 60 s; a long drain
/// waits (a reset after 120 s only for an empty failed or leaving lobby); a Host lobby with no holder is ended "host
/// alone". Only differing bytes (the create, the reset, a repair's entry) stop it, with a version sentence. Off: build
/// 23 (the six stops and "Restart the game").
pub fn live_host_repair() -> bool {
    live(Live::HostRepair)
}

/// Live switch `link_lifecycle` (coop.rs, steam.rs, session_probe.rs `drive_p2p`; docs/plans/2026-12-07b/06-rejoin-in-
/// place-link.md, planned fix C1-C3, C5 and D's link part of spec 01): the side channel's link ends cleanly. A received
/// goodbye mutes the link in the pump that read it and ends it (the host passes the leaving guest over in its lobby
/// until it is seen gone); every end closes the Steam session (after our own goodbye was acknowledged; toward a partner
/// without this fix only a broken session); a link start closes a broken leftover; a refused send closes, accepts and
/// says hello again; a guest lost 30 s more and not joining ends its link; a host whose lobby is no longer its own ends
/// it; the old game-link ping closes its channel 0. Off: build 23's link (a goodbye only recorded, "link kept", no
/// close, no repair, the ping's channel left open, a host give-up leaves its lobby).
pub fn live_link_lifecycle() -> bool {
    live(Live::LinkLifecycle)
}

/// Live switch `rejoin_retry` (features/auto_session.rs, session_flow.rs, steam.rs; same spec, owner decision 4): a
/// guest whose join failed for a reason that can pass (no answer, a lost link, a failed game join, a refused lobby)
/// tries again by itself, F9's own call, 3, 5, 10, 20 s apart and then every 30 s, at most 5 minutes; never after a
/// goodbye, an own leave, a build that differs or a world that is not listed. Its failure sentences are held for the
/// series, which says "Couldn't reach your partner's world." only at its end. A host whose own lobby was lost within
/// 60 s waits 30 s (not 8 s) for a listed lobby to go. Off: build 23 (every failure says its text, F9 is the only
/// retry, the 8 s wait).
pub fn live_rejoin_retry() -> bool {
    live(Live::RejoinRetry)
}

/// Live switch `session_drop_watch` (session_probe.rs; docs/plans/2026-12-07c/01-session-end-never-crashes.md): log only.
/// The host's type-6 send step line gains the session state, the member it sends to and whether that member was reset
/// before, the last suppressed leave and the caller; each member that joins the session's connection list is named (its
/// state, identity, auth flag and an older member for the same player); the host logs every member's connection state
/// and last packet at a guest's rest and at each of its own load ends; a guest logs the host member's state at a leave
/// request and each change of it. Off: none of these lines (build 23). The refusing session-request callback, its
/// refusal line, the dispatcher dump, the ping context and the crash block have no switch.
pub fn live_session_drop_watch() -> bool {
    live(Live::SessionDropWatch)
}

/// Live switch `boss_start_any_player` (boss_start.rs; docs/plans/2026-12-07c/03-boss-starts-for-either-player.md, owner
/// decision 8 "Pull the host in"): on the host in a session, a recognised boss start's "entity 10000 inside the start
/// region, count 1" test also reads true for a living guest copy inside that region (the game's own containment test),
/// but only while the host is loaded, no guest's join is open, out of a cutscene for 1 s, alive and not held; otherwise
/// the start waits (the game's own false, asked again every frame). A distance start (Margit) counts the same way. Off:
/// only the host's body starts the host's boss, the decision lines still name a guest copy inside; off in the switch file
/// at start with `party_place` off too: not hooked ([`party_place_off_at_start`]).
pub fn live_boss_start_any_player() -> bool {
    live(Live::BossStartAnyPlayer)
}

/// Live switch `boss_target_watch` (boss_watch.rs; docs/plans/2026-12-07c/04-boss-targets-probe.md, PORT item 129,
/// probe): on the host each fight boss's AI target once a second and on change, the host's death marks, the guest
/// copies' chr type and team, the fight's own flags; on a guest its own chr type and team; on both roles the sprint
/// stamina in a fight (battle state unknown). Off: no boss_watch lines (the per-fight event caps of motion.rs stay: they only add lines build 23 cut).
pub fn live_boss_target_watch() -> bool {
    live(Live::BossTargetWatch)
}

/// Live switch `boss_retarget` (boss_watch.rs, same spec, owner decision 9): on the host, a fight boss whose AI target
/// is this game's dead or held player while another player lives in the fight gets the game's own 2004[16] pair (the
/// target clear `0x1402CA4F0`, then the replan `0x1402CA830`), at most every 2 s, stopped for the death after three
/// re-picks; a boss with no target for 3 s gets the replan alone (every 3 s at most, 10 a fight). Off: the boss's AI is
/// never touched (build 23); the target lines are still written.
pub fn live_boss_retarget() -> bool {
    live(Live::BossRetarget)
}

/// Live switch `wipe_reset_first` (docs/plans/2026-12-07c/05-boss-wipe-and-grace.md, decisions 1-4, 9): a wipe (every
/// player down in a boss fight) is owed on a guest before its reload; it clears the fight's temp flags with no cap
/// before the reload call, a bar that fills at its load end while the wipe is owed is taken down by the game's own
/// bar-off, a followed world reset clears the fight's whole block, and the host sends progress kind 51 only after a
/// wipe it saw. Off: build 23 (the guest's reset only after the host's notice, 56-capped; no guard; no kind 51).
pub(crate) fn live_wipe_reset_first() -> bool {
    live(Live::WipeResetFirst)
}

/// Live switch `grace_gate_watch` (same spec, probe): leave_watch's grace-prompt lines in a session after every own
/// load end and at the session end, 90 s each, 300 lines a session. Off: leave_watch as build 23 (never in a session).
pub(crate) fn live_grace_gate_watch() -> bool {
    live(Live::GraceGateWatch)
}

/// Live switch `hold_by_place` (same spec, decision 7): the hold reads the other player's fresh place message too.
/// Off: only this game's copy of it (build 23); the skip-reason lines are written anyway.
pub(crate) fn live_hold_by_place() -> bool {
    live(Live::HoldByPlace)
}

/// Live switch `grace_gate_clear` (same spec, decisions 11-12): reserved; the gate was the going-home button lock, answered
/// by `kept_guest_prompts` (docs/PORT-2.7.2.0.md items 130 and 187). On or off, nothing is cleared by it.
pub(crate) fn live_grace_gate_clear() -> bool {
    live(Live::GraceGateClear)
}

/// Live switch `item_dialog_watch` (item_popup.rs, boss_clear.rs; docs/plans/2026-12-07c/06-one-reward-popup-at-a-time.md,
/// log only): every item-lot award on a session game with the item dialog and the popup menu before and after the call,
/// for 60 s after an award each open, close and replace of the item dialog and the popup menu's top job and each fill
/// and emptying of the item-get queue (menu gate, buttons, movement; the first window asks for input.rs's read-only pad
/// capture), and a warning for a replaced job left listed 10 s. Off: none of those lines and no pad capture asked by
/// this probe; boss_clear's guest samples keep their new fields. (`award_one_at_a_time` next to it is reserved: answered by `kept_guest_prompts`.)
pub fn live_item_dialog_watch() -> bool {
    live(Live::ItemDialogWatch)
}

/// Live switch `melina_mirror` (talk_sync.rs, melina_mirror.rs, this file; docs/plans/2026-12-07c/07-melina-on-both-
/// screens.md decisions 1-7): Melina at a grace is shown on the other players' games beside the player she talks to (their
/// own grace controller armed with the game's own command 128), listen-only there; only the talking player's game ends
/// her. Off: build 23 (she exists only on the resting player's game); the 128 / 129 lines are written anyway.
pub fn live_melina_mirror() -> bool {
    live(Live::MelinaMirror)
}

/// Live switch `roundtable_trip` (travel.rs, flag_sync.rs; same spec, decisions 8-10): a guest's yes to Melina's
/// Roundtable offer makes the guest's own trip there (the game's WarpPlayer entry), in the host's world; a completed load
/// into the Roundtable writes the arrival state into the guest's own save; the host's arrival flag 105 passes the load
/// settle; the trip flag 11109786 is never shared. Off: build 23 (the yes does nothing, 105 dropped by the settle,
/// 11109786 shared).
pub fn live_roundtable_trip() -> bool {
    live(Live::RoundtableTrip)
}

/// Live switch `world_mirror` (world_mirror.rs, flag_sync.rs; docs/plans/2026-12-07c/08-world-mirror-npcs.md): a guest in
/// the host's world asks for the host's NPC spot flag groups (the thousands-digit-9 group of each loaded map block) and
/// the NPC quest blocks 3100-4999 after the join, every load, every followed reset and every change of its loaded blocks;
/// the differing bits are written quietly into its per-world view only (flag mode 1, a per-world group node), never its
/// own save. Off: build 23 (no asks, no answers, no writes); the learner fix and `transient-flags-2.txt` stay.
pub fn live_world_mirror() -> bool {
    live(Live::WorldMirror)
}

/// Live switch `presence_diff` (world_mirror.rs, draw_watch.rs; same spec), log only: the bank 2004 handler's character
/// enables (2004[5]) logged on both games, the host's shown characters and assets sent with each mirror answer, and 10 s
/// after a mirror the guest names each one the host shows and it hides, with the deciding event and its flags. Off: no
/// 2004[5] lines, no enables kept, no diff.
pub fn live_presence_diff() -> bool {
    live(Live::PresenceDiff)
}

/// Live switch `revive_watch` (revive_players.rs, docs/plans/2026-12-07c/09-revived-copy-slides.md): probe. A revived
/// partner copy is followed: the faded-out line names the animation it froze in; the after lines come at +1, +3 and
/// +10 s with its animation and play time, ragdoll state, death-done latch, death flag, +0x1C9 bit 7, +0x1C8 bits, fall
/// and action words, set entry flags and the path; for 3 s its latch is read every frame (one warning when its death
/// handler ran again) and for 10 s every animation change is logged. Off: build 23's revive lines only. (Its neighbour
/// `revive_full`, the game's own in-place revive, is reserved and gates nothing: its research stopped it, PORT item
/// 134.)
pub fn live_revive_watch() -> bool {
    live(Live::ReviveWatch)
}

/// Live switch `guest_npc_signs` (sign_watch.rs, docs/plans/2026-12-07c/10-gold-signs-for-the-guest.md, PORT item 135):
/// the host sends what its own game shows of each gold (NPC) summon sign, and the session guest forces its sign rule
/// to "shown" (the context's debug byte +0x69) only for a sign the host shows, fresh within 2 s; a guest's touch of a
/// gold sign is sent to the host, whose game summons the NPC through its own summon (party limit and asked list), and
/// the guest is told the answer; field signs the host's scripts place or delete are mirrored onto the guest. Off: the
/// guest's game decides alone (vanilla's phantom rule: no gold signs) and touches run the guest's own summon (build
/// 23); the sign_view lines are still written. Off in the switch file at start: the sign context and the sign delete
/// are not hooked at all, and the add and the summon only if `sign_watch` is on (the add and the summon hooks follow
/// either switch: with `sign_watch` off and this on, they act for the gold signs and write no probe line).
pub fn live_guest_npc_signs() -> bool {
    live(Live::GuestNpcSigns)
}

/// Live switch `log_budgets` (docs/plans/2026-12-07c/11-logs-that-last-and-fewer-hitches.md decisions 1, 2 and 4): the
/// log's caps are per load, per talk script, per 30 s talk window and per trace window, with session totals only as a
/// safety cap (talk questions 6000, trace 60,000); the trace skips messages to this game itself and counts message 0x26
/// per window; the per-player stats and the presence roster are written on change or every 30 s; the steady probe pings
/// are counted per peer, not logged one by one; the slow-frame line's "ours" adds the hooks' time. Off:
/// build 23's session caps and volume.
pub fn live_log_budgets() -> bool {
    live(Live::LogBudgets)
}

/// Live switch `os_query_budget` (door_watch.rs, same spec decision 3): once a frame has spent 2 ms in OS memory
/// queries, the budgeted callers ([`crate::door_watch::readable`], `readable_now`) read "not now" for the rest of that
/// frame (they already try again on a later frame); decision callers (`readable_always`, `Known`) are never budgeted.
/// The load-long region cache was not built (research R3: no complete static proof; PORT item 136), so the 1 s answer
/// life stays. Off: build 23 (the 1 s cache and the 0.5 s count budget only). The slowest-query line is written either
/// way.
pub fn live_os_query_budget() -> bool {
    live(Live::OsQueryBudget)
}

/// Live switch `combat_watch` (combat_watch.rs, net_trace.rs, partner_motion.rs; docs/plans/2026-12-07/01-combat-probes.md,
/// PORT item 137), log only: every parry the game's parry test fires and every hit between a player and anything else
/// (the game's own authority table value, what the hit sent), the combat messages one by one in combat, the enemies'
/// copies (animation starts, update mode, 0x04 gaps), which game runs which enemy, stance breaks, and HP lines with
/// their own allowance. Off at start ([`combat_watch_off_at_start`]): the hit functions are not hooked (build 23). Off
/// later: no line.
pub fn live_combat_watch() -> bool {
    live(Live::CombatWatch)
}

/// Live switch `fast_enemy_sync` (enemy_sync.rs; docs/plans/2026-12-07/03-fast-enemy-sync.md): this game's 0x04 sender
/// (the positions of the enemies it runs) starts a pass every frame instead of every 83 ms, whenever every game of the
/// session offers it in its combat hello (spec 02) and no load is near; read at start for the hook too
/// ([`fast_enemy_sync_off_at_start`]). Off: the timer check is not hooked (with the file at start), the hello does not
/// offer it, so no game of the session sends fast (build 23).
pub fn live_fast_enemy_sync() -> bool {
    live(Live::FastEnemySync)
}

/// Live switch `smooth_enemy` (partner_motion.rs; same spec, research 4): an enemy copy updated every frame is chased
/// with at least two frames (three with `smooth_partner_more`) as the time since its last record. Off: enemy copies as
/// the game does it, and the hello offers neither the floor nor fast enemy sync (build 23).
pub fn live_smooth_enemy() -> bool {
    live(Live::SmoothEnemy)
}

/// Live switch `parry_claim_watch` (claim_watch.rs; docs/plans/2026-12-07/04-parry-claims-dry-run.md, log only): every
/// parry claim on both games is logged (sent, received, the owner's outcome or what its state checks would have done,
/// the lead, the owner's own parry, the parrier's copy around it), and without spec 05's fast claim the claim goes as a
/// side-channel word. It rides on `combat_watch` (the build 24 merge's choice, PORT item 140): the hit hooks are
/// installed on `combat_watch` alone ([`combat_watch_off_at_start`]), its tick hands claim_watch the parries and hits, and
/// the hello offers claim logging only with them, so `combat_watch` off (at start or later) silences claims too; its
/// install line says so. Off: no claim lines, no claim words, no record kept, and the hello does not offer claim logging
/// (build 23).
pub fn live_parry_claim_watch() -> bool {
    live(Live::ParryClaimWatch)
}

/// Live switch `crit_every_enemy` (features/crit_coop.rs, owner 2026-12-08: "the other player could hit the enemy/boss
/// while they are in the riposte or stagger animation"): crit co-op walks every map character set (build 23 walked the
/// open field only, so dungeons, castles and boss arenas never got it) and, since build 25 (PORT item 157), opens a
/// player's hit on an enemy in its crit at the damage apply's crit gate (the flag word stays as the game set it): in a
/// session only, never the thrower's own hit (review of item 157).
/// Off: build 23's open-field-only clear, crit or not.
pub fn live_crit_every_enemy() -> bool {
    live(Live::CritEveryEnemy)
}

/// Live switch `death_gate_clear` (docs/plans/2026-12-08/01-guest-death-after-a-boss-kill.md decision 1, PORT item 143):
/// a guest's own death start clears the death chain's stop byte that a boss clear it stayed for left set. Off: build 24
/// (the byte is left; the line still logs it).
pub fn live_death_gate_clear() -> bool {
    live(Live::DeathGateClear)
}

/// Live switch `death_restart_driver` (same spec, decision 2): an unheld own death whose chain stops is finished from
/// where it stopped, once per death. Off: build 24 (the watchdog only logs; the chain line still logs).
pub fn live_death_restart_driver() -> bool {
    live(Live::DeathRestartDriver)
}

/// Live switch `boss_clear_joinable` (boss_clear.rs + session_probe.rs, spec 2026-12-08 02, PORT item 144): a boss kill
/// no longer closes a kept host session to joiners (+0x18 put back after the kill's "close to joiners", or the call
/// skipped while a player is still arriving), and the roster add clears a stray +0x18 before it reads it. Off: build 24.
pub fn live_boss_clear_joinable() -> bool {
    live(Live::BossClearJoinable)
}

/// Live switch `kick_reopen` (session_probe.rs + features/auto_session.rs, same spec): a kick of the linked partner by
/// the roster add reopens the host's world by itself once it is alone and quiet; the refused guest waits for the
/// reopen instead of counting a failed try. Off: build 24's kick and retries.
pub fn live_kick_reopen() -> bool {
    live(Live::KickReopen)
}

/// Live switch `copy_flip_watch` (log only; docs/plans/2026-12-08/03-partners-never-blink-after-a-ride.md, PORT item
/// 145): the flip watch of every remote player copy (partner_motion.rs), each remote rider's ride end (horse_watch.rs) and
/// the partner window line also on 5 shifts or 20 snaps. Off: build 24's lines only.
pub fn live_copy_flip_watch() -> bool {
    live(Live::CopyFlipWatch)
}

/// Live switch `ride_end_resync` (same spec, F2): a remote rider still linked to its horse a second after its ride-end
/// message (or flipping its block words while linked), or a flickering copy still linked to a horse copy that is parked,
/// is unlinked through the game's own ride end (`0x1404751B0`, as the game's own receive does for a ride end with both
/// copies active). Off: build 24 (no correction).
pub fn live_ride_end_resync() -> bool {
    live(Live::RideEndResync)
}

/// Live switch `horse_copy_vanilla_sync` (same spec, F4): another player's horse copy that nobody rides (a ridden one has
/// `horse_no_jump`, spec 2026-12-28/10) gets no enemy floor, and this game
/// sends its own horse in the fast enemy sync's forced passes at most every 67 ms (the game's own timer). Off: build 24
/// (horse copies floored, the own horse sent every frame).
pub fn live_horse_copy_vanilla_sync() -> bool {
    live(Live::HorseCopyVanillaSync)
}

/// Live switch `intro_by_walker` (docs/plans/2026-12-08/04-boss-intro-by-the-walker.md, PORT item 146): a boss intro
/// belongs to its walker (no warp of the host for a guest walker, the walker's skip, the walker's lone wipe). Off: build
/// 24.
pub fn live_intro_by_walker() -> bool {
    live(Live::IntroByWalker)
}

/// Live switch `intro_far_none` (same spec, decisions 3, 4 and 7's fallback): a far partner gets no intro. Off: everyone
/// sees every intro.
pub fn live_intro_far_none() -> bool {
    live(Live::IntroFarNone)
}

/// Live switch `parry_claims` (docs/plans/2026-12-08/05-one-parry-verdict.md, PORT item 147; owner: "The guest appeared
/// to land parries, but they still took the damage from the boss."): one parry verdict with every partner whose game
/// offers it (parry_sole.rs: the copy-parry suppression and the apply point; claim_watch.rs: the refusals and the
/// breaker). Off: build 24 (vanilla copy-parries, claim words logged as would apply).
pub fn live_parry_claims() -> bool {
    live(Live::ParryClaims)
}

/// Live switch `parry_two_requests` (docs/plans/2026-12-09b/05-margit-needs-two-parries.md, PORT item 174; owner: Margit
/// "staggered (riposte) after one parry instead of the usual two"): the parrier's game sends its copy's pending
/// reaction with the claim (`claim2`) and the owner's apply uses it over its own parried reaction (design B; design A,
/// a second request before the bytes, does nothing: research R1). Off: build 26.
pub fn live_parry_two_requests() -> bool {
    live(Live::ParryTwoRequests)
}

/// Live switch `cutscene_start_stall` (docs/plans/2026-12-09b/06-melina-scene-stall-and-trip-home.md R5, PORT item
/// 175): a guest's scene stalled in its start is ended through the scene's own abort flag. Off: build 26.
pub fn live_cutscene_start_stall() -> bool {
    live(Live::CutsceneStartStall)
}

/// Live switch `trip_home_watch` (docs/plans/2026-12-09b/06 decision 2, PORT item 175): a load stalled after Cleanup
/// is probed and the player told. Off: build 26.
pub fn live_trip_home_watch() -> bool {
    live(Live::TripHomeWatch)
}

/// Live switch `scene_busy_pause` (docs/plans/2026-12-09b/06 decision 3, PORT item 175): the guest's busy word and the
/// host's pause of the forced enemy 0x04. Off: build 26.
pub fn live_scene_busy_pause() -> bool {
    live(Live::SceneBusyPause)
}

/// Live switch `whistle_after_share` (docs/plans/2026-12-09b/07 decision 3, PORT item 176): the whistle given in the
/// world comes with a message (R3 found no step to do instead). Off: build 26.
pub fn live_whistle_after_share() -> bool {
    live(Live::WhistleAfterShare)
}

/// Live switch `crit_hit_no_release` (docs/plans/2026-12-09b/08-crit-hit-keeps-the-throw.md decision 1, PORT item 177):
/// an opened crit hit's release byte is kept at 0 while the enemy is thrown. Off: build 26.
pub fn live_crit_hit_no_release() -> bool {
    live(Live::CritHitNoRelease)
}

/// Live switch `melina_anim_mirror` (docs/plans/2026-12-09b/13-melina-gestures-mirrored.md decisions 1-2, PORT item
/// 182; reserved in build 26): Melina's animation changes sent (kind 75) and played on the mirror. Off: build 26.
pub fn live_melina_anim_mirror() -> bool {
    live(Live::MelinaAnimMirror)
}

/// Live switch `melina_face_here` (docs/plans/2026-12-09b/14-melina-faces-this-player.md decision 1, PORT item 183):
/// the mirror faces this game's player. Off: build 26 (the sender's yaw).
pub fn live_melina_face_here() -> bool {
    live(Live::MelinaFaceHere)
}

/// Live switch `spectate_swap_highlight` (docs/plans/2026-12-09b/15-spectate-swap-cue.md decisions 1-3, PORT item 184;
/// reserved in build 26): a watched slot change plays the game's own flash on the spectator. Off: build 26.
pub fn live_spectate_swap_highlight() -> bool {
    live(Live::SpectateSwapHighlight)
}

/// Live switch `spectate_pouch` (docs/plans/2026-12-09b/16-spectate-pouch.md, PORT item 185): the watched player's
/// pouch on the spectator's HUD. Off: build 26.
pub fn live_spectate_pouch() -> bool {
    live(Live::SpectatePouch)
}

/// Live switch `send_budget` (docs/plans/2026-12-28/01, PORT item 186; send_budget.rs, read when a session is made).
/// Off: the game's 256 chunks a partner.
pub fn live_send_budget() -> bool {
    live(Live::SendBudget)
}

/// Live switch `reset_fast_tick` (docs/plans/2026-12-28/01, PORT item 186; net_watch.rs). Off: build 27's settle rule
/// alone.
pub fn live_reset_fast_tick() -> bool {
    live(Live::ResetFastTick)
}

/// Live switch `recv_pool_large` (docs/plans/2026-12-28/01, PORT item 186; send_budget.rs, read when a session is made).
/// Off: the game's 2048 chunks.
pub fn live_recv_pool_large() -> bool {
    live(Live::RecvPoolLarge)
}

/// Live switch `kept_guest_prompts` (docs/plans/2026-12-28/02, PORT item 187; leave_lock.rs, boss_clear.rs). Off: build
/// 27, the going-home lock stays until a load.
pub fn live_kept_guest_prompts() -> bool {
    live(Live::KeptGuestPrompts)
}

/// Live switch `role_reward_veto` (docs/plans/2026-12-28/02 decision 5, PORT item 187; leave_lock.rs through flag_sync's
/// award hook). Off: a guest also gets the helper's lot.
pub fn live_role_reward_veto() -> bool {
    live(Live::RoleRewardVeto)
}

/// Live switch `temp_flags_follow_map` (docs/plans/2026-12-28/03, PORT item 188; temp_life.rs). Off: build 27.
pub fn live_temp_flags_follow_map() -> bool {
    live(Live::TempFlagsFollowMap)
}

/// Live switch `party_place` (docs/plans/2026-12-28/04, PORT item 189; party_view.rs). Off: only recognised boss starts count
/// a guest's body (`boss_start_any_player`).
pub fn live_party_place() -> bool {
    live(Live::PartyPlace)
}

/// Live switch `networked_flags_now` (docs/plans/2026-12-28/04 decision 6, PORT item 189; flag_sync.rs). Off: such flags wait
/// 20 s, and only "on" is sent.
pub fn live_networked_flags_now() -> bool {
    live(Live::NetworkedFlagsNow)
}

/// Live switch `held_host_alive` (docs/plans/2026-12-28/05 decision 7, PORT item 190; party_view.rs). Off: a boss's next step
/// that needs a living host waits for one, as in build 27.
pub fn live_held_host_alive() -> bool {
    live(Live::HeldHostAlive)
}

/// Live switch `fight_entered_step` (docs/plans/2026-12-28/06 decisions 1 and 2, PORT item 191; fight_mark.rs). Off: a guest
/// let in first is never marked by its own game.
pub fn live_fight_entered_step() -> bool {
    live(Live::FightEnteredStep)
}

/// Live switch `fight_copy_mark` (docs/plans/2026-12-28/06 decision 3, PORT item 191; fight_mark.rs). Off: a copy that lost
/// the mark stays without it.
pub fn live_fight_copy_mark() -> bool {
    live(Live::FightCopyMark)
}

/// Live switch `scene_net_drain` (docs/plans/2026-12-28/07 decision 8, PORT item 192; scene_drain.rs). Off: the host's messages
/// wait in the receive pool while a guest's scene plays.
pub fn live_scene_net_drain() -> bool {
    live(Live::SceneNetDrain)
}

/// Live switch `rest_lock_guard` (docs/plans/2026-12-28/08 decisions 1 to 3, PORT item 193; rest_lock.rs). Off: build 27.
pub fn live_rest_lock_guard() -> bool {
    live(Live::RestLockGuard)
}

/// Live switch `mount_real_branch` (docs/plans/2026-12-28/09, PORT item 194; horse_watch.rs). Off: build 27, a partner's mount
/// seats it at once.
pub fn live_mount_real_branch() -> bool {
    live(Live::MountRealBranch)
}

/// Live switch `horse_no_jump` (docs/plans/2026-12-28/10 decisions 1 and 2, PORT item 195; partner_motion.rs). Off: build 27's
/// floors and the game's limit.
pub fn live_horse_no_jump() -> bool {
    live(Live::HorseNoJump)
}

/// Live switch `horse_anchor` (docs/plans/2026-12-28/10 decision 4, PORT item 195; horse_watch.rs). Off: a horse copy made
/// mid-world keeps its origin.
pub fn live_horse_anchor() -> bool {
    live(Live::HorseAnchor)
}

/// Live switch `guest_script_rewards` (docs/plans/2026-12-28/11 decisions 1 to 3, PORT item 196; guest_alone.rs). Off: only
/// the host's copy of a script gives its reward.
pub fn live_guest_script_rewards() -> bool {
    live(Live::GuestScriptRewards)
}

/// Live switch `owner_table_release` (docs/plans/2026-12-28/11 decision 4, PORT item 196; guest_alone.rs). Off: a claimed
/// entry stays until the session ends.
pub fn live_owner_table_release() -> bool {
    live(Live::OwnerTableRelease)
}

/// Live switch `guest_alone_watch` (docs/plans/2026-12-28/11 decision 5, PORT item 196; guest_alone.rs), log only.
pub fn live_guest_alone_watch() -> bool {
    live(Live::GuestAloneWatch)
}

/// Live switch `guest_hand_waits` (docs/plans/2026-12-28/15, PORT item 198; hand_waits.rs). Off: only the host's own hit,
/// gesture or spell counts where a script waits for one.
pub fn live_guest_hand_waits() -> bool {
    live(Live::GuestHandWaits)
}

/// Live switch `story_flags_kept` (docs/plans/2026-12-28/13, PORT item 199; flag_sync.rs). Off: every flag of the shop table is
/// per player and every second "on" is learned as temporary.
pub fn live_story_flags_kept() -> bool {
    live(Live::StoryFlagsKept)
}

/// Live switch `story_flag_repair` (docs/plans/2026-12-28/16, PORT item 201; flag_sync/story_repair.rs). Off: a boss-story flag
/// the own world missed stays off.
pub fn live_story_flag_repair() -> bool {
    live(Live::StoryFlagRepair)
}

/// Live switch `guest_team_as_host` (docs/plans/2026-12-28/14, PORT item 200; guest_body.rs). Off: a helper's own team.
pub fn live_guest_team_as_host() -> bool {
    live(Live::GuestTeamAsHost)
}

/// Live switch `force_parry_sole` (docs/plans/2026-12-09/04-force-parry-one-verdict.md, PORT item 161): the slot-9 hook
/// also leaves a sole partner's copy-parry at the defender's force-parry block to the partner's game (parry_sole.rs).
/// Off: build 25 (that block judged on this game too).
pub fn live_force_parry_sole() -> bool {
    live(Live::ForceParrySole)
}

/// Live switch `crit_thrown_hits` (docs/plans/2026-12-09/05-crit-coop-hits-and-stance.md decisions 1-3, PORT item 162):
/// crit co-op's may-hit hook lets the other player's hit on a thrown enemy go on, the copy view tells a partner copy
/// doing the crit, and the window is the thrown phase plus bit 3 after the get-up (features/crit_coop.rs). Off: build
/// 25 (the last thrown frame and a 3 s tail).
pub fn live_crit_thrown_hits() -> bool {
    live(Live::CritThrownHits)
}

/// Live switch `crit_stance_kept` (same spec, decision 4): an opened hit's stance damage is zeroed in the apply that
/// runs (features/crit_coop.rs). Off: opened hits take stance (build 25).
pub fn live_crit_stance_kept() -> bool {
    live(Live::CritStanceKept)
}

/// Live switch `scripted_loss_host_dies` (docs/plans/2026-12-28/05-the-loss-asks-the-whole-party.md, PORT items 163 and 190):
/// while another player stands in the Chapel's fight, 10010030's two tests on the host are answered "not lost" (boss_rules
/// decides, party_view answers), the host is not held at 1 HP, and its death is held like any boss death; after a wipe the
/// arrival scene waits for the others (boss_intro). Off: build 25 (the host's 1 HP or death ends the fight for both).
pub fn live_scripted_loss_host_dies() -> bool {
    live(Live::ScriptedLossHostDies)
}

/// Live switch `npc_sign_anywhere` (docs/plans/2026-12-09/07-guest-signs-without-the-host.md, PORT item 164): with
/// `guest_npc_signs`, the sign event's area test passes on the host for a guest standing at the sign (its own test, a
/// fresh area word), the host sends each sign's availability (kind 73) instead of its shown byte, and answers a
/// guest's request without that byte (sign_watch.rs). Off: build 25 (the host's game must show the sign).
pub fn live_npc_sign_anywhere() -> bool {
    live(Live::NpcSignAnywhere)
}

/// Whether the switch file says `npc_sign_anywhere` is off when the hooks are installed (read once, as
/// [`melina_watch_off_at_start`]): with `melina_watch` and `boss_start_distance` off too, the distance test hook is not
/// installed.
/// Live switch `partner_touch_request` (docs/plans/2026-12-09/08-graces-touched-the-games-way.md decisions 1-2, PORT item
/// 165): a partner's grace touch is requested here through the game's own touch request once its block is loaded
/// (game_banner.rs), and a guest's flag-only grace gets the request before its check ([`grace_repair_before`]). Off:
/// build 25.
pub fn live_partner_touch_request() -> bool {
    live(Live::PartnerTouchRequest)
}

/// Live switch `grace_unloaded_unusable` (same spec, decision 4): a guest's grace whose block is not loaded answers not
/// usable ([`gate_grace_check`]'s lift and env 37). Off: build 25. It never was the Table's prompt at other graces: the
/// common grace script picks that prompt by the flag 11102790, which `temp_flags_follow_map` ends (PORT item 188).
pub fn live_grace_unloaded_unusable() -> bool {
    live(Live::GraceUnloadedUnusable)
}

/// Live switch `talk_key_owner` (docs/plans/2026-12-09/09-talk-heard-on-both-games.md decisions 1-3, PORT item 166): talk
/// keys carry the owner, END waits for every script of the key, a line starts on the owner's script. Off: build 25.
pub fn live_talk_key_owner() -> bool {
    live(Live::TalkKeyOwner)
}

/// Live switch `talk_on_mirror` (same spec, decision 4): Melina's relayed lines start on her mirror's own talk script.
/// Off: build 25.
pub fn live_talk_on_mirror() -> bool {
    live(Live::TalkOnMirror)
}

/// Live switch `melina_rearm_in_range` (docs/plans/2026-12-09/10-melina-mirror-on-time-and-moving.md decision 1, PORT
/// item 167): the mirror's arm waits for this player to be in the grace script's talk range; 10 frames per script in
/// range. Off: build 25.
pub fn live_melina_rearm_in_range() -> bool {
    live(Live::MelinaRearmInRange)
}

/// Live switch `dismount_waits` (docs/plans/2026-12-09/11-a-riding-partner-looks-right.md decision 1, PORT item 168): a
/// dismount start's disagreeing words unlink the rider copy only after `DISMOUNT_MIN` unless it really flips. Off:
/// build 25.
pub fn live_dismount_waits() -> bool {
    live(Live::DismountWaits)
}

/// Live switch `rider_no_snap` (same spec, decision 3; the rule since docs/plans/2026-12-28/10 decision 3): a seated rider's
/// own chase rests, its horse copy carries it; this game's own horse goes out every frame while it carries this player. Off:
/// build 25.
pub fn live_rider_no_snap() -> bool {
    live(Live::RiderNoSnap)
}

/// Live switch `spectate_ammo` (docs/plans/2026-12-09/12-spectating-shows-ammo-and-swaps.md decision 1, PORT item
/// 169): the spectator's HUD ammo element shows the watched player's ammo. Off: build 25.
pub fn live_spectate_ammo() -> bool {
    live(Live::SpectateAmmo)
}

pub(crate) fn npc_sign_anywhere_off_at_start() -> bool {
    let Some(path) = live_file() else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| live_file_value(&text, LIVE_NAMES[Live::NpcSignAnywhere as usize].0) == Some(false))
}

/// Live switch `spirit_stones` (docs/plans/2026-12-08/06-spirit-ashes-in-co-op.md decisions 1-2, PORT item 148, owner:
/// "The host and guest was also unable to use spirit summons. It was grayed out."): the rebirth monuments' env 234 reads
/// "not in multiplayer" in a session, and the stateInfo-373 input is answered for a stone a monument set. Off: build 24.
pub fn live_spirit_stones() -> bool {
    live(Live::SpiritStones)
}

/// Live switch `spirit_slots` (same spec, decisions 3-5 as built): a guest's own spawn slot and creates that never
/// delete this game's own characters. Off: build 24's spirit sharing.
pub fn live_spirit_slots() -> bool {
    live(Live::SpiritSlots)
}

/// Live switch `melina_spot` (docs/plans/2026-12-08/08-melina-where-she-stands.md, PORT item 150; owner: "The guest saw
/// and heard melina, but experienced them facing and placed in the wrong direction."): the grace talk character's
/// placement is a returning hook; the sender records where its game placed her and sends it with its SHOW, the receiver
/// overwrites its own game's pick after it. Off: the SHOW goes at the sender's 128 with no spot and the receiver keeps
/// the game's own pick beside the watching player (build 24 in effect: its write before the placement was discarded).
pub fn live_melina_spot() -> bool {
    live(Live::MelinaSpot)
}

/// Live switch `melina_rearm` (same spec, decision 4): a SHOW whose armed script did not create her within 2 s goes
/// back to pending with that script tried, so the next script with the same key is armed and a heartbeat re-arms it.
/// Off: one arm try per SHOW (build 24).
pub fn live_melina_rearm() -> bool {
    live(Live::MelinaRearm)
}

/// Live switch `roundtable_arrival_wait` (spec 2026-12-08/08, review fix): the Roundtable arrival check retries for 5 s
/// after a load; that retry is what first lets plan 2026-12-07c/07 decision 9's arrival writes run in play. Off: build
/// 24's single check on the first in-world frame.
pub fn live_roundtable_arrival_wait() -> bool {
    live(Live::RoundtableArrivalWait)
}

/// Live switch `grace_banner_near` (docs/plans/2026-12-08/09-the-games-own-banners.md, owner ruling R2): a partner near a
/// grace another player discovers gets the game's own LOST GRACE DISCOVERED banner (with its sound and the place-name
/// popup), a far one our text; a grace lit here by the partner's own touch is not sent back as this player's discovery,
/// and the guest's "Site of grace added to your own world" is logged only for it. Off: build 24's rule (our text when the
/// flag was off here), the echo and the notice as build 24.
pub fn live_grace_banner_near() -> bool {
    live(Live::GraceBannerNear)
}

/// Live switch `boss_banner_far` (same spec, owner ruling R3): a boss kill another player's game made gets the game's own
/// felled banner here, with that player's type, when this game did not show its own (the player was away from the
/// fight). Off: nothing for a far player. Our old boss text is gone either way (R3,
/// no switch).
pub fn live_boss_banner_far() -> bool {
    live(Live::BossBannerFar)
}

/// Live switch `mirror_cheap_reads` (docs/plans/2026-12-08/10-world-mirror-without-hitches.md, PORT item 152): the world
/// mirror reads only inside the flag heap it learns once per (mode switches, load), with one OS query (at most
/// `unseamless_core::world_mirror::HEAP_RANGES_MAX`), its answers keyed without draw_watch's generation; the host
/// re-reads every 5 s (sooner after a load); draw_watch's lines use the keep path's page answers; net_watch's slow-frame
/// "ours" counts OS queries once. It also carries the per-world tree fix (cap 131,072, a partial walk never kept as the
/// whole), so it is the switch for the first live per-world flag writes on a guest. Off: build 24's per-read OS checks
/// (and their hitches), 0.5 s re-reads, the old line, and build 24's tree walk (cap 8192: no per-world writes).
pub fn live_mirror_cheap_reads() -> bool {
    live(Live::MirrorCheapReads)
}

/// Live switch `coop_write_saves` (flag_sync.rs, docs/plans/2026-12-08/11-co-op-progress-survives-a-quit.md, PORT item
/// 153): a guest's co-op writes into its own world ask for the game's save 2 s after the last one, and are kept in
/// `pending-home-flags.txt` until a save is confirmed; the first load of a later run writes again the ones a quit or a
/// crash lost (not saved, not changed since). Off: build 24 (no save request, no pending file; the first-load check
/// still logs).
pub fn live_coop_write_saves() -> bool {
    live(Live::CoopWriteSaves)
}

/// Live switch `pass_time_menu_only` (docs/plans/2026-12-08/12-only-the-grace-menu-passes-time.md, PORT item 154): a guest
/// sends the host only its grace menu's "pass time" (the talk command's request applied by the time controller), never an
/// event script's or a load's time set, and the host ignores a request within 60 s of its own clock (an echo). Off: every
/// guest time set is sent and applied (build 24).
pub fn live_pass_time_menu_only() -> bool {
    live(Live::PassTimeMenuOnly)
}

/// Live switch `held_death_place` (docs/plans/2026-12-08/13-the-first-wipe-and-small-fixes.md decision 1, PORT item
/// 155): this player's held death, or its death in a boss fight, sends its dead place at once and every second while it
/// lasts (respawn_target). Off: build 24 (only while another player asks or is dead).
pub fn live_held_death_place() -> bool {
    live(Live::HeldDeathPlace)
}

pub(crate) fn live(which: Live) -> bool {
    LIVE_ON[which as usize].load(Ordering::Relaxed)
}

/// Resolve a landmark patch and apply it now (switches start on); kept for [`live_poll`] to toggle.
pub(crate) fn live_patch(which: Live, name: &str, landmark: &[pelite::pattern::Atom], offset: isize, expect: u8, bytes: &[u8]) {
    let Some(site) = crate::patch::resolve_landmark(name, landmark, offset, expect) else {
        return;
    };
    if !LIVE_ON[which as usize].load(Ordering::Relaxed) {
        // Off at start: the game's bytes stay; the switch file can turn it on later (run 48: off switches were
        // patched at start and never put back).
        // SAFETY: a landmark-checked .text site of `bytes.len()` bytes, read only.
        let orig: Vec<u8> = (0..bytes.len()).map(|i| unsafe { site.add(i).read_volatile() }).collect();
        log::info!("solo_rules: '{name}' ready, not applied (live switch {} is off)", LIVE_NAMES[which as usize].0);
        if let Ok(mut list) = LIVE_PATCHES.lock() {
            list.push((which as usize, site as usize, bytes.to_vec(), orig));
        }
        return;
    }
    // SAFETY: a landmark-checked .text site of `bytes.len()` bytes.
    match unsafe { crate::patch::apply_named(&format!("solo_rules: {name}"), site, bytes) } {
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

/// A switch's value in the switch file's text (pure): None when the file was written with older defaults ([`live_poll`]
/// rewrites it from this build's) or does not name it; the last line naming it wins, as in [`live_poll`].
fn live_file_value(text: &str, name: &str) -> Option<bool> {
    if !text.contains(LIVE_FILE_STAMP) {
        return None;
    }
    text.lines()
        .filter_map(|line| {
            let (n, v) = line.split('#').next()?.trim().split_once('=')?;
            (n.trim() == name).then(|| v.trim())
        })
        .filter_map(|v| match v {
            "on" | "true" | "1" => Some(true),
            "off" | "false" | "0" => Some(false),
            _ => None,
        })
        .next_back()
}

/// Whether the switch file says `melina_watch` is off when the hooks are installed (read once, at install: its log-only
/// hooks are then not installed at all, build 20's code path). Any other answer (no file, older defaults, on) installs
/// them; the switch still gates every line.
pub(crate) fn melina_watch_off_at_start() -> bool {
    let Some(path) = live_file() else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| live_file_value(&text, LIVE_NAMES[Live::MelinaWatch as usize].0) == Some(false))
}

/// Whether the switch file says `melina_mirror` is off when the hooks are installed (read once, at install, as
/// [`melina_watch_off_at_start`]; docs/plans/2026-12-07c/07 review fix): the placement hook is then not installed and
/// talk commands 128 / 129 get build 23's log-only jump-back hooks (none with `melina_watch` off too), so no switch
/// value is left with a replacing hook on every dynamic talk character's dismiss. Any other answer (no file, older
/// defaults, on) installs the mirror's hooks; the switch still gates their bodies.
pub(crate) fn melina_mirror_off_at_start() -> bool {
    let Some(path) = live_file() else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| live_file_value(&text, LIVE_NAMES[Live::MelinaMirror as usize].0) == Some(false))
}

/// Whether the switch file says `melina_share` is off (read once, when flag_sync first reads its learned transient list,
/// as [`melina_watch_off_at_start`]): the grace conversation flags then stay out of the transient seed for the run (build
/// 21's seed), whatever the switch says later. Any other answer (no file, older defaults, on) follows the switch.
pub(crate) fn melina_share_off_at_start() -> bool {
    let Some(path) = live_file() else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| live_file_value(&text, LIVE_NAMES[Live::MelinaShare as usize].0) == Some(false))
}

/// Whether the switch file says `door_watch` is off when the hooks are installed (read once, at install, as
/// [`melina_watch_off_at_start`]): the action-button region function is then not hooked at all (the game's own region
/// test runs untouched). Any other answer (no file, older defaults, on) installs the region hook, which forwards every
/// argument; the switch still gates every line.
pub(crate) fn door_watch_off_at_start() -> bool {
    let Some(path) = live_file() else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| live_file_value(&text, LIVE_NAMES[Live::DoorWatch as usize].0) == Some(false))
}

/// Whether the switch file says `sign_watch` is off when the hooks are installed (read once, at install, as
/// [`door_watch_off_at_start`]): the sign add and the summon are then not hooked for the probe (still hooked for
/// `guest_npc_signs` when that is on at start). Any other answer (no file, older defaults, on) installs both hooks; the
/// switch still gates every probe line.
pub(crate) fn sign_watch_off_at_start() -> bool {
    let Some(path) = live_file() else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| live_file_value(&text, LIVE_NAMES[Live::SignWatch as usize].0) == Some(false))
}

/// Whether the switch file says `guest_npc_signs` is off when the hooks are installed (read once, at install, as
/// [`sign_watch_off_at_start`]): the sign context and the sign delete are then not hooked at all (and the add and the
/// summon only if `sign_watch` is on). Any other answer (no file, older defaults, on) installs them; the switch still
/// gates every change.
pub(crate) fn guest_npc_signs_off_at_start() -> bool {
    let Some(path) = live_file() else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| live_file_value(&text, LIVE_NAMES[Live::GuestNpcSigns as usize].0) == Some(false))
}

/// Whether the switch file says `combat_watch` is off when the hooks are installed (read once, at install, as
/// [`sign_watch_off_at_start`]): the two hit functions are then not hooked at all. Any other answer (no file, older
/// defaults, on) installs both log-only hooks; the switch still gates every line.
pub(crate) fn combat_watch_off_at_start() -> bool {
    let Some(path) = live_file() else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| live_file_value(&text, LIVE_NAMES[Live::CombatWatch as usize].0) == Some(false))
}

/// Whether the switch file says `parry_claims` is off when the hooks are installed (read once, at install, as
/// [`combat_watch_off_at_start`]): the parry test and the apply point are then not hooked at all (build 24's code). Any
/// other answer (no file, older defaults, on) installs both; the switch still gates every suppression and apply.
pub(crate) fn parry_claims_off_at_start() -> bool {
    let Some(path) = live_file() else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| live_file_value(&text, LIVE_NAMES[Live::ParryClaims as usize].0) == Some(false))
}

/// Whether the switch file says `rejoin_watch` is off when the hooks are installed (read once, at install, as
/// [`door_watch_off_at_start`]; session_probe installs before the first [`live_poll`], when `LIVE_ON` still holds the
/// built-in default): the container cleanup and the two establish handlers are then not hooked at all (build 22's code).
/// Any other answer (no file, older defaults, on) installs the three log-only entry hooks; the switch still gates every
/// line.
pub(crate) fn rejoin_watch_off_at_start() -> bool {
    let Some(path) = live_file() else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| live_file_value(&text, LIVE_NAMES[Live::RejoinWatch as usize].0) == Some(false))
}

/// Whether the switch file says `fast_enemy_sync` is off when the hooks are installed (read once, at install, as
/// [`sign_watch_off_at_start`]): the timer check is then not hooked at all (build 23). Any other answer (no file, older
/// defaults, on) installs the forwarding hook; the switch still gates every forced answer.
pub(crate) fn fast_enemy_sync_off_at_start() -> bool {
    let Some(path) = live_file() else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| live_file_value(&text, LIVE_NAMES[Live::FastEnemySync as usize].0) == Some(false))
}

/// Whether the switch file says `smooth_enemy` is off when the hooks are installed (read once, at install, as
/// [`sign_watch_off_at_start`]): the enemy chase's apply and snap test are then not hooked at all (build 23). Any other
/// answer installs both; the switch still gates every floor.
pub(crate) fn smooth_enemy_off_at_start() -> bool {
    let Some(path) = live_file() else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| live_file_value(&text, LIVE_NAMES[Live::SmoothEnemy as usize].0) == Some(false))
}

/// Whether the switch file says `join_rebuild` is off when the hooks are installed (read once, at install, as
/// [`rejoin_watch_off_at_start`]): the container cleanup's entry hook, which records the holders the game released, is
/// then installed only with `rejoin_watch` on. Any other answer (no file, older defaults, on) installs it.
pub(crate) fn join_rebuild_off_at_start() -> bool {
    let Some(path) = live_file() else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| live_file_value(&text, LIVE_NAMES[Live::JoinRebuild as usize].0) == Some(false))
}

/// Whether the switch file says both `party_place` and `boss_start_any_player` are off when the hooks are installed (read
/// once, at install, as [`door_watch_off_at_start`]): the region tests are then not hooked at all. Any other answer (no
/// file, older defaults, on) installs them; the switches still gate every answer.
pub(crate) fn party_place_off_at_start() -> bool {
    let Some(path) = live_file() else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| place_rules_off(&text))
}

/// The switch file's part of [`party_place_off_at_start`] (pure).
fn place_rules_off(text: &str) -> bool {
    [Live::PartyPlace, Live::BossStartAnyPlayer].into_iter().all(|s| live_file_value(text, LIVE_NAMES[s as usize].0) == Some(false))
}

/// Whether the switch file says `intro_by_walker` is off when the hooks are installed (read once, at install, as
/// [`melina_watch_off_at_start`]; spec 2026-12-08/04 review fix): boss_intro then installs none of its three replacing
/// hooks and cutscene_watch puts back build 24's log-only hooks (the bank-2002 one gated by `melina_watch` as in build
/// 24). Any other answer (no file, older defaults, on) installs boss_intro's hooks; the switch still gates their bodies.
pub(crate) fn intro_by_walker_off_at_start() -> bool {
    let Some(path) = live_file() else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| live_file_value(&text, LIVE_NAMES[Live::IntroByWalker as usize].0) == Some(false))
}

/// Whether the switch file says `pass_time_menu_only` is off when the hooks are installed (read once, at install, as
/// [`door_watch_off_at_start`]; spec 2026-12-08/12 review fix): the time controller's request (the grace menu's pass
/// time) is then not hooked at all (build 24's code), and every guest time set is forwarded for the run. Any other
/// answer (no file, older defaults, on) installs the observe-only request hook; the switch still gates the rule.
pub(crate) fn pass_time_menu_only_off_at_start() -> bool {
    let Some(path) = live_file() else { return false };
    std::fs::read_to_string(path).is_ok_and(|text| live_file_value(&text, LIVE_NAMES[Live::PassTimeMenuOnly as usize].0) == Some(false))
}

/// Read the switch file (every ~4th tick) and apply changes; writes it when missing.
fn live_poll() {
    if !LIVE_TICKS.fetch_add(1, Ordering::Relaxed).is_multiple_of(4) {
        return;
    }
    let Some(path) = live_file() else {
        return;
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) if text.contains(LIVE_FILE_STAMP) => text,
        old => {
            // No file, or one written with older defaults (a switch turned off after a crash would stay on): the
            // file is rewritten from this build's defaults; an old one is kept beside it.
            if old.is_ok() {
                let _ = std::fs::rename(&path, path.with_extension("old.txt"));
                log::info!("solo_rules: the live switch file had older defaults; rewritten {LIVE_FILE_STAMP}");
            }
            let mut out = format!(
                "# unseamless-coop live switches: name = on|off (read every ~2 s while the game runs) {LIVE_FILE_STAMP}\n"
            );
            for (i, (name, what)) in LIVE_NAMES.iter().enumerate() {
                let on = if LIVE_ON[i].load(Ordering::Relaxed) { "on" } else { "off" };
                out.push_str(&format!("{name} = {on}    # {what}\n"));
            }
            let _ = std::fs::write(&path, out);
            return;
        }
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
                if let Err(e) = unsafe { crate::patch::apply_named(&format!("solo_rules: live switch {name}"), *site as *mut u8, bytes) } {
                    log::warn!("solo_rules: live switch {name}: patch write failed: {e:?}");
                }
            }
        }
    }
}

/// 23. **A rest resets the world in a session.** Solo: a rest sets `CSEventWorldAreaTimeCtrl+0xEC` (the
///     respawn wait, `0x140610510`), the sit animation's EzState message 20 fires `OnEvent_BonfireRespawn`,
///     the grace's condition counts down and calls the world reset `0x1405F48C0` (no arguments: clears the
///     non-active block managers, has WorldChrMan tear down and re-create every chr set, ...) and clears
///     `+0xEC`. In a session that request never came (static analysis could not say why). Now, during the
///     wait step (`0x1406102B0`, `+0xEC` = 1):
///     - the host calls the reset itself, clears the wait, and counts a world reset (side channel
///       `usc_reset`);
///     - a guest clears the wait and counts a rest (`usc_rest`), but does not reset its copy of the host's
///       world itself;
///     - the host resets when a guest's rest count grows; a guest resets (follows) when the host's reset
///       count grows. Live switch `rest_resets`.
const REST_WAIT_STEP_OFFSET: usize = 0x1_4061_02b0 - 0x1_4000_0000;
const REST_WAIT_STEP_PROLOGUE: [u8; 14] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0xF3, 0x0F, 0x10, 0x42, 0x08, 0x48, 0x8B, 0xD9];
const WORLD_RESET_OFFSET: usize = 0x1_405f_48c0 - 0x1_4000_0000;
const WORLD_RESET_PROLOGUE: [u8; 11] = [0x48, 0x83, 0xEC, 0x28, 0x48, 0x8B, 0x0D, 0x1D, 0x8A, 0x77, 0x03];
/// The last host reset count a guest followed, and the last guest rest total the host answered
/// (`u32::MAX` = not seen yet: the first value read is the baseline, not a reset).
static RESETS_FOLLOWED: AtomicU32 = AtomicU32::new(u32::MAX);
static RESTS_ANSWERED: AtomicU32 = AtomicU32::new(u32::MAX);

/// Run the game's world reset (game thread). Returns whether it ran. `followed`: this guest follows its host's reset
/// (flag_sync then turns its stale temp map flags off and asks the host about them); flag_sync samples its seen temp
/// map flags around the call either way (docs/plans/2026-12-04/02-world-state-drift.md).
fn world_reset(base: usize, why: &str, followed: bool) -> bool {
    let site = base + WORLD_RESET_OFFSET;
    if base == 0 || !code_reads(site, &WORLD_RESET_PROLOGUE) {
        log::warn!("solo_rules: the world reset moved; not run ({why})");
        return false;
    }
    crate::flag_sync::world_reset_now();
    crate::net_watch::note_world_reset();
    log::info!("solo_rules: world reset — {why}");
    crate::flag_sync::before_world_reset();
    // SAFETY: byte-checked entry of a no-argument function the game calls from its rest and warp steps on
    // this (game) thread.
    unsafe { std::mem::transmute::<usize, extern "win64" fn()>(site)() };
    crate::flag_sync::after_world_reset(followed);
    true
}

fn gate_rest_wait(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let ctrl = r.rcx as usize;
        if ctrl < 0x10000 {
            return;
        }
        // The respawn wait's timeout, at the moment the step reads it (in a session only).
        if is_host() || is_client() {
            let wait = (ctrl + 0xf8) as *mut f32;
            // SAFETY: the live CSEventWorldAreaTimeCtrl's f32 timeout, read by this step.
            let current = unsafe { wait.read_volatile() };
            if current > REST_WAIT_IN_SESSION {
                unsafe { wait.write_volatile(REST_WAIT_IN_SESSION) };
                if !REST_WAIT_CHANGED.swap(true, Ordering::Relaxed) {
                    log::info!("solo_rules: rest respawn wait {current} s -> {REST_WAIT_IN_SESSION} s (session)");
                }
            }
        }
        if peek::<u8>(ctrl + 0xec) == 0 || !live(Live::RestResets) {
            return;
        }
        let base = IMAGE_BASE.load(Ordering::Relaxed);
        if is_host() {
            if world_reset(base, "the host rested", false) {
                crate::steam::WORLD_RESETS_TO_PUBLISH.fetch_add(1, Ordering::Relaxed);
            }
        } else if is_client() {
            let n = crate::steam::GUEST_RESTS_TO_PUBLISH.fetch_add(1, Ordering::Relaxed) + 1;
            crate::grace_watch::on_guest_rest();
            // Spec 2026-12-09/01: the guest-rest probe.
            story_guest_rest();
            log::info!("solo_rules: the guest rested (#{n}) — asking the host to reset the world");
        } else {
            return;
        }
        // SAFETY: the live ctrl's respawn-wait byte (what 0x140610510(ctrl, 0) writes).
        unsafe { ((ctrl + 0xec) as *mut u8).write_volatile(0) };
    }));
    call_original(r, ori) as usize
}

/// The load sequence at the host's death (`u32::MAX`: alive / not tracking).
static HOST_DEATH_LOAD: AtomicU32 = AtomicU32::new(u32::MAX);

/// Risk P10 (docs/PLAYTHROUGH-RISKS.md): a host's death respawn reloads its world, which resets the enemies there; a
/// guest is not reloaded, so its copy of the host's world kept them dead. When the host is alive again after a load
/// that followed its death, the reset is published like a rest's (the guests run the game's world reset,
/// `world_resets`).
fn host_death_resets(session: Option<LobbyState>) {
    if session != Some(LobbyState::Host) || !live(Live::RestResets) {
        HOST_DEATH_LOAD.store(u32::MAX, Ordering::Relaxed);
        HOST_DEATH_PUBLISH_WAITS.store(false, Ordering::Relaxed);
        return;
    }
    let load = crate::world_load::seq();
    match player_alive() {
        Some(false) => {
            if HOST_DEATH_LOAD.load(Ordering::Relaxed) == u32::MAX {
                HOST_DEATH_LOAD.store(load, Ordering::Relaxed);
            }
        }
        Some(true) => {
            let at = HOST_DEATH_LOAD.swap(u32::MAX, Ordering::Relaxed);
            if at != u32::MAX && at != load {
                // Spec 2026-12-05b/01 F1 (belt and braces: the guest's follow waits for its own scene anyway): the
                // publish waits while the host's own scene plays.
                if reset_quiet_now() {
                    publish_host_death("");
                } else if !HOST_DEATH_PUBLISH_WAITS.swap(true, Ordering::Relaxed) {
                    log::info!(
                        "solo_rules: the host respawned after its death — the guests are told once this game's cutscene / load / map exit has been over 1 s"
                    );
                }
            }
        }
        None => {}
    }
    if HOST_DEATH_PUBLISH_WAITS.load(Ordering::Relaxed) && reset_quiet_now() && HOST_DEATH_PUBLISH_WAITS.swap(false, Ordering::Relaxed) {
        publish_host_death(" (after this game's cutscene)");
    }
}

/// The host's death reset waits for its own scene (spec 2026-12-05b/01 F1).
static HOST_DEATH_PUBLISH_WAITS: AtomicBool = AtomicBool::new(false);

fn publish_host_death(when: &str) {
    crate::steam::WORLD_RESETS_TO_PUBLISH.fetch_add(1, Ordering::Relaxed);
    log::info!("solo_rules: the host respawned after its death (its world was reset) — the guests reset theirs{when}");
}

/// A world reset waiting for this game's cutscene, load or map exit (docs/plans/2026-12-05b/01-cutscene-end-black-
/// screen.md F1). Build 20: the guest followed the host's rest reset 1.7 s into Melina's scene and its scene's end wait
/// never passed (the reset starts a rebuild of the character and geometry managers the end wait checks).
struct PendingReset {
    why: String,
    /// The host's branch (a guest rested: the host resets and publishes), else the guest's (it follows).
    host: bool,
    /// What came in while it waited.
    of: ResetOf,
    /// This game's load count when the first one came in: a load since then reset the world already.
    load_at: u32,
    first_seen: std::time::Instant,
    /// How many resets came in while it waited (the first included); they run as one.
    count: u32,
}
static PENDING_RESET: std::sync::Mutex<Option<PendingReset>> = std::sync::Mutex::new(None);

/// Where a reset comes from; several that wait together run as one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ResetOf {
    /// A rest (switch `rest_resets`): the host's reset is published to its guests.
    rest: bool,
    /// The host's reset for a guest that joined in place (spec 2026-12-28/08, review): that guest ran its own, nothing is
    /// published, and the join counts as open until this one ran.
    join: bool,
}

impl ResetOf {
    const REST: ResetOf = ResetOf { rest: true, join: false };
    const JOIN: ResetOf = ResetOf { rest: false, join: true };

    fn with(self, other: ResetOf) -> ResetOf {
        ResetOf { rest: self.rest || other.rest, join: self.join || other.join }
    }

    /// What is left with the switch `rest_resets` off (None: nothing waits any more).
    fn without_rests(self) -> Option<ResetOf> {
        self.join.then_some(ResetOf::JOIN)
    }
}

/// Whether this game's cutscene plays (or one is queued), its rest event is about to play or to end one (spec 2026-12-28/08), a
/// load runs or a map exit runs.
fn reset_busy() -> bool {
    crate::cutscene_watch::scene_busy()
        || crate::rest_lock::defers_reset()
        || crate::join_speed::in_load()
        || crate::join_speed::map_exit_state().is_some_and(|s| s != 0)
        || own_fight_defers_reset()
}

/// Spec 2026-12-08/04 decision 11 (`intro_by_walker`): a guest whose own boss fight is on, in a fight it walked into
/// (the host's notice named it the walker this load; review fix: never a fight the host started), follows the host's
/// world reset only after that fight ends (kill, wipe, leave); said once per fight.
fn own_fight_defers_reset() -> bool {
    static SAID: AtomicBool = AtomicBool::new(false);
    let guest = crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state == LobbyState::Client).unwrap_or(false);
    let waits = live(Live::IntroByWalker)
        && guest
        && unseamless_core::boss_intro::reset_waits(crate::boss_rules::fight_on(), crate::boss_intro::walked_here());
    if !waits {
        SAID.store(false, Ordering::Relaxed);
        return false;
    }
    if !SAID.swap(true, Ordering::Relaxed) {
        log::info!("solo_rules: world reset deferred (following the host's rest) - this game's own boss fight is on");
    }
    true
}

/// Whether a world reset (or its publish) may run now: the switch `reset_after_cutscene` off, or nothing busy and the
/// scene over for a second.
fn reset_quiet_now() -> bool {
    !crate::solo_rules::live_reset_after_cutscene()
        || unseamless_core::cutscene::reset_due(reset_busy(), crate::cutscene_watch::idle_for(), 0, 0)
            == unseamless_core::cutscene::ResetStep::Run
}

/// Run the reset of a branch: the host publishes a rest's to its guests, a guest follows. Returns whether it ran.
fn run_reset(base: usize, host: bool, of: ResetOf, why: &str) -> bool {
    let ran = if of.join { crate::instant_join::rest(base, why) } else { world_reset(base, why, !host) };
    if ran && host && of.rest {
        crate::steam::WORLD_RESETS_TO_PUBLISH.fetch_add(1, Ordering::Relaxed);
    }
    ran
}

/// The host's reset for a guest's join in place (instant_join, the game thread): as a rest's, never inside this game's own
/// scene, rest event, load or map exit.
pub(crate) fn join_reset(base: usize, who: &str) {
    reset_seen(base, true, ResetOf::JOIN, &format!("{who}'s instant join"));
}

/// Whether the host's reset for a guest's join still waits (net_watch: that join is open until it ran).
pub(crate) fn join_reset_waits() -> bool {
    PENDING_RESET.try_lock().map_or(true, |p| p.as_ref().is_some_and(|p| p.of.join))
}

/// A reset came in: it runs now unless this game is busy (or the scene ended less than a second ago); then it waits,
/// joining a reset already waiting.
fn reset_seen(base: usize, host: bool, of: ResetOf, why: &str) {
    let Ok(mut pending) = PENDING_RESET.lock() else {
        run_reset(base, host, of, why);
        return;
    };
    if pending.as_ref().is_some_and(|p| p.host != host) {
        *pending = None;
    }
    if let Some(p) = pending.as_mut() {
        p.count += 1;
        p.of = p.of.with(of);
        return;
    }
    if reset_quiet_now() {
        drop(pending);
        run_reset(base, host, of, why);
        return;
    }
    log::info!(
        "solo_rules: world reset deferred ({why}) — this game's cutscene / load / map exit is busy; it runs once that has been over 1 s"
    );
    *pending = Some(PendingReset { why: why.to_string(), host, of, load_at: crate::world_load::seq(), first_seen: std::time::Instant::now(), count: 1 });
}

/// Per tick: a waiting reset of this branch runs, waits or is dropped ([`unseamless_core::cutscene::reset_due`]). With the
/// switch off a waiting one runs at once (build 20 would have run it when it came in), unless this game loaded since.
fn pending_reset_tick(base: usize, host: bool) {
    use unseamless_core::cutscene::{ResetStep, reset_due};
    let Ok(mut pending) = PENDING_RESET.lock() else { return };
    let Some(p) = pending.as_ref() else { return };
    if p.host != host {
        *pending = None;
        return;
    }
    let load = crate::world_load::seq();
    let on = live_reset_after_cutscene();
    let idle = if on { crate::cutscene_watch::idle_for() } else { std::time::Duration::MAX };
    match reset_due(on && reset_busy(), idle, p.load_at, load) {
        ResetStep::Wait => {}
        ResetStep::Drop => {
            if p.of.join {
                // The load reset this world: that guest's join is over.
                crate::net_watch::world_reset_seen("this game's load, for a guest's instant join");
            }
            if dropped_reset_publishes(p.host, p.of) {
                // Review 2026-12-05: the host's load reset its world, but the guests' copies were not; they follow it
                // as build 20 would have had them follow the rest reset (each guest defers it for its own scene).
                crate::steam::WORLD_RESETS_TO_PUBLISH.fetch_add(1, Ordering::Relaxed);
                log::info!(
                    "solo_rules: deferred world reset dropped ({}) — this game loaded meanwhile (load {} -> {load}); the guests reset theirs",
                    p.why,
                    p.load_at
                );
            } else {
                log::info!("solo_rules: deferred world reset dropped ({}) — this game loaded meanwhile (load {} -> {load})", p.why, p.load_at);
            }
            *pending = None;
        }
        ResetStep::Run => {
            let Some(p) = pending.take() else { return };
            drop(pending);
            let why = format!(
                "{} (deferred {:.1} s; {} reset(s) came in meanwhile)",
                p.why,
                p.first_seen.elapsed().as_secs_f32(),
                p.count
            );
            run_reset(base, host, p.of, &why);
        }
    }
}

/// Whether a deferred reset dropped for this game's load is still published to the guests (pure): on the host (a guest
/// rested), yes: its load reset the host's world, not the guests' copies (risk P10). A guest's follow is not: its own
/// load reset its world. Nor is one that waited for a join only: it is never published.
fn dropped_reset_publishes(host: bool, of: ResetOf) -> bool {
    host && of.rest
}

/// Out of a session (or with the switch `rest_resets` off): nothing waits.
fn pending_reset_clear(why_dropped: &str) {
    if let Ok(mut pending) = PENDING_RESET.lock()
        && let Some(p) = pending.take()
    {
        log::info!("solo_rules: deferred world reset dropped ({}) — {why_dropped}", p.why);
    }
}

/// One step of a rest / reset counter read off the lobby: `(the new baseline, whether it counts as a change)`.
/// `u32::MAX` means "nothing read": it puts the baseline back, so the first value read after it is a baseline
/// again and not a change (a host that keeps its session: the next guest's count starts below the last one's).
fn rests_step(last: u32, now: u32) -> (u32, bool) {
    if now == u32::MAX {
        return (u32::MAX, false);
    }
    (now, last != u32::MAX && now != last)
}

/// A waiting reset's step in a session: it runs when due, or is dropped once the switch `rest_resets` is off
/// (review 2026-12-05b: like `host_death_resets`, the off switch also stops a reset deferred while it was on). A join's
/// waits on: it does not hang on that switch.
fn pending_reset_step(base: usize, host: bool) {
    if !live(Live::RestResets) {
        let join = PENDING_RESET.lock().is_ok_and(|mut pending| {
            let left = pending.as_ref().and_then(|p| p.of.without_rests());
            if let (Some(p), Some(left)) = (pending.as_mut(), left) {
                p.of = left;
            }
            left.is_some()
        });
        if !join {
            pending_reset_clear("switch rest_resets off");
            return;
        }
    }
    pending_reset_tick(base, host);
}

/// Per tick: the host answers its guests' rests; a guest follows the host's resets.
fn world_resets(base: usize, lobby: Option<LobbyState>) {
    match lobby {
        Some(LobbyState::Host) => {
            RESETS_FOLLOWED.store(u32::MAX, Ordering::Relaxed);
            let (next, changed) =
                rests_step(RESTS_ANSWERED.load(Ordering::Relaxed), crate::steam::GUEST_RESTS_FROM_GUESTS.load(Ordering::Relaxed));
            RESTS_ANSWERED.store(next, Ordering::Relaxed);
            if changed && live(Live::RestResets) {
                // Spec 2026-12-05b/01 F1: never inside this game's cutscene, load or map exit.
                reset_seen(base, true, ResetOf::REST, "a guest rested");
            }
            pending_reset_step(base, true);
        }
        Some(LobbyState::Client) => {
            RESTS_ANSWERED.store(u32::MAX, Ordering::Relaxed);
            let (next, changed) = rests_step(RESETS_FOLLOWED.load(Ordering::Relaxed), crate::steam::world_resets_from_host());
            RESETS_FOLLOWED.store(next, Ordering::Relaxed);
            if changed && live(Live::RestResets) {
                reset_seen(base, false, ResetOf::REST, "following the host's world reset");
            }
            pending_reset_step(base, false);
        }
        _ => {
            RESETS_FOLLOWED.store(u32::MAX, Ordering::Relaxed);
            RESTS_ANSWERED.store(u32::MAX, Ordering::Relaxed);
            pending_reset_clear("this game is no longer in that session role");
        }
    }
}

/// 24. **A remote player held inactive.** Seventh run: after the guest's stay-in-session respawn the host
///     kept the guest's PlayerIns at status 2 / target 2 (invisible). The target decision `0x140400CF0`
///     forces target 4 (mask 0xFFF) when `ChrIns+0x53A` bit 4 is set (`0x14040141D`). With the live switch
///     `force_players_active` on (off by default), every non-local player entry with target 2 gets it.
static FORCED_PLAYERS: AtomicU32 = AtomicU32::new(0);

fn force_players_active() {
    use eldenring::cs::WorldChrMan;
    let _ = crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize).unwrap_or(0);
        let set = &wcm.player_chr_set;
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array; plain field reads of the entry.
            let entry = unsafe { set.entries.as_ptr().add(i) } as usize;
            let chr = peek::<usize>(entry);
            if chr < 0x10000 || chr == main || peek::<u8>(entry + 9) != 2 {
                continue;
            }
            let flags = (chr + 0x53a) as *mut u8;
            // SAFETY: a byte of the entry's live ChrIns (the game's own force-active flag).
            unsafe { flags.write_volatile(flags.read_volatile() | 0x10) };
            let n = FORCED_PLAYERS.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 10 {
                log::info!("solo_rules: remote player entry {i} held inactive — force-active flag set (#{n})");
            }
        }
    });
}

/// 25. **A guest's fast travel stays in the host's world** (owner: "Each player should be able to travel
///     to graces on their own while still staying in the hosts world"). The warp core `0x1405F8E70`
///     requests the load (`0x14067C1A0(1)`) and then leaves the session unless the protocol is 7 or this
///     is its own world (`0x14067B290`). For a guest (lobby 6, protocol 6, a Remote world) it first makes
///     the two calls of the game's own stay-in-the-host's-world reload (`0x140CB2A60(G, 0)`,
///     `0x140CA0FD0(_, 1)`; see 12), so the warp reloads at its target inside the host's world. A death
///     already switched to protocol 7 in the go-home hook and is left alone. Live switch `guest_travel`.
const WARP_CORE_OFFSET: usize = 0x1_405f_8e70 - 0x1_4000_0000;
const WARP_CORE_PROLOGUE: [u8; 12] = [0x48, 0x89, 0x5C, 0x24, 0x10, 0x57, 0x48, 0x83, 0xEC, 0x20, 0xB1, 0x01];
static TRAVELS: AtomicU32 = AtomicU32::new(0);

/// This mod's own image (base, size), found once from an address inside it ((0, 0) when Windows does not say).
fn own_image() -> (usize, usize) {
    static OWN: std::sync::OnceLock<(usize, usize)> = std::sync::OnceLock::new();
    *OWN.get_or_init(|| {
        use windows::Win32::System::LibraryLoader::{
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleHandleExW,
        };
        let mut module = windows::Win32::Foundation::HMODULE::default();
        // SAFETY: a plain query; with FROM_ADDRESS the name argument is an address inside this mod's own code, and the
        // handle is not counted (nothing to free).
        let got = unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                windows::core::PCWSTR(own_image as *const u16),
                &mut module,
            )
        };
        let base = module.0 as usize;
        if got.is_err() || base == 0 {
            return (0, 0);
        }
        (base, crate::net_watch::image_size(base))
    })
}

/// ilhook's trampoline of the go-home hook (the moved first bytes of the game's go-home wrapper, `0x140596450`), set
/// before each call of it; 0 until the first. An address to compare, never read.
static GO_HOME_TRAMPOLINE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// How far into a trampoline its moved call returns: the wrapper's `sub rsp, 0x28` (4 bytes) and the call, moved as a
/// 6-byte `call [rip+x]`, so the return lands 10 bytes in; the span leaves room.
const TRAMPOLINE_SPAN: usize = 0x40;

/// The caller part of the warp line (pure): an rva inside the game image; outside it the caller is this mod (spec
/// 2026-12-05b/06 item 7): inside this mod's own image, the go-home hook's trampoline (the wrapper's call of the warp
/// core, moved there by the hook: a dead guest's stay-in-session reload, build 20's G:9784), or elsewhere with the address.
/// Without the game image's size (0), build 20's wrapped rva.
fn warp_caller_text(ret: usize, game: (usize, usize), own: (usize, usize), go_home: usize) -> String {
    let inside = |(base, size): (usize, usize)| size != 0 && ret >= base && ret - base < size;
    if game.1 == 0 || inside(game) {
        format!("caller rva {:#x}", ret.wrapping_sub(game.0))
    } else if inside(own) {
        "caller: this mod".to_string()
    } else if go_home != 0 && inside((go_home, TRAMPOLINE_SPAN)) {
        "caller: this mod (the go-home wrapper's call, run from this mod's go-home hook)".to_string()
    } else {
        format!("caller: this mod ({ret:#x}, outside the game image)")
    }
}

fn gate_warp_core(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let base = IMAGE_BASE.load(Ordering::Relaxed);
        let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(base) } else { 0 };
        let Some(manager) = crate::sdk::with_instance::<CSSessionManager, _>(|s| s as *const CSSessionManager as usize)
        else {
            return;
        };
        let (lobby, protocol) = (peek::<u32>(manager + 0xc), peek::<u32>(manager + 0x10));
        let gm = peek::<usize>(base + GAME_MAN_OFFSET);
        let remote = peek::<u8>(gm + 0xbca) != 0;
        // 2026-12-05b/06 item 7: a return address outside the game image (this mod's own warp call) is named as such,
        // not printed as a negative rva.
        let ret = if r.rsp != 0 { peek::<usize>(r.rsp as usize) } else { 0 };
        let who = warp_caller_text(
            ret,
            (base, crate::net_watch::image_size(base)),
            own_image(),
            GO_HOME_TRAMPOLINE.load(Ordering::Relaxed),
        );
        log::info!("solo_rules: warp requested ({who}, lobby {lobby}, protocol {protocol}, remote world {remote})");
        WARP_REQUEST_MS.store(crate::net_watch::mono_ms() + 1, Ordering::Relaxed);
        // Travel together: a trip of a living player is offered to the partner once it arrives. 2026-12-07b
        // (`death_restart_runs`): a death restart's warp is never one, whatever the HP reads (the host's HP-1 death in
        // the Chapel went out as a living host's "A" trip; its story move is sent by follow_host after the load).
        let death_warp = DEATH_WARP.load(Ordering::Relaxed);
        if !death_warp && player_alive() == Some(true) {
            TRAVEL_LOAD.store(crate::world_load::seq().wrapping_add(1), Ordering::Relaxed);
        }
        crate::travel::on_warp_requested(unseamless_core::death_restart::warp_is_living_trip(player_alive() == Some(true), death_warp), caller);
        // A guest's warp that leaves the host's world (it stays only as a client in protocol 7, or 6 with
        // guest travel): its home point is where it stands now (owner: "The guest should spawn where they
        // ended in the host world").
        // (A guest's home point for the trip home is written before the trip's target is read: grace_watch's hook on
        // 0x140595BF0. Here it came after it, so the spot was converted against the old block.)
        if lobby != 6 || protocol != 6 || !remote || !live(Live::GuestTravel) {
            return;
        }
        let (set_reentry, send_warping) = (base + SET_REENTRY_OFFSET, base + SEND_WARPING_OFFSET);
        if !code_reads(set_reentry, &SET_REENTRY_PROLOGUE) || !code_reads(send_warping, &SEND_WARPING_PROLOGUE) {
            log::warn!("solo_rules: the stay-in-session reload's functions moved; the guest's warp leaves the session");
            return;
        }
        type SetReentry = unsafe extern "win64" fn(usize, u8);
        type SendWarping = unsafe extern "win64" fn(*mut u8, u8);
        // SAFETY: byte-checked entries; the calls the game's own 0x1405F3950 makes before this same warp
        // core, on the game thread.
        unsafe {
            std::mem::transmute::<usize, SetReentry>(set_reentry)(manager, 0);
            let mut scratch = [0u8; 16];
            std::mem::transmute::<usize, SendWarping>(send_warping)(scratch.as_mut_ptr(), 1);
        }
        let n = TRAVELS.fetch_add(1, Ordering::Relaxed) + 1;
        log::info!("solo_rules: the guest travels on its own and stays in the host's world (#{n})");
    }));
    call_original(r, ori) as usize
}

#[cfg(test)]
mod live_default_tests {
    use super::*;

    /// A switch is off by default exactly when its description says it starts OFF (2026-12-03: the defaults had
    /// slipped two places against the names, which would have turned instant_join off and quick_old_map_release on).
    #[test]
    fn only_the_switches_that_say_they_start_off_are_off() {
        let off: Vec<&str> =
            LIVE_NAMES.iter().enumerate().filter(|(i, _)| !LIVE_ON[*i].load(Ordering::Relaxed)).map(|(_, (n, _))| *n).collect();
        let says_off: Vec<&str> = LIVE_NAMES.iter().filter(|(_, what)| what.contains("OFF")).map(|(n, _)| *n).collect();
        assert_eq!(off, says_off);
        assert_eq!(
            off,
            [
                "force_players_active",
                "quick_tex_wait",
                "quick_lod_wait",
                "reentry_reads_arrivals",
                "reentry_reads_all",
                "quick_old_map_release",
                "grace_list_repair",
                "smooth_partner_more"
            ]
        );
    }

    /// The three lists stay in step: the newest switch is found under its own name.
    #[test]
    fn the_new_switch_sits_at_its_own_name() {
        assert_eq!(LIVE_NAMES[Live::AskOwnersAtJoin as usize].0, "ask_owners_at_join");
        assert!(live(Live::AskOwnersAtJoin));
    }

    /// The session switches sit together in all three lists, under their own names, and start on. (They were the last
    /// three until the world-state-drift switches were appended after them.)
    #[test]
    fn the_session_switches_sit_together_and_on() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::SessionFlow as usize, Live::SessionRepeat as usize + 2);
        let three: Vec<&str> = LIVE_NAMES[Live::SessionRepeat as usize..=Live::SessionFlow as usize].iter().map(|(n, _)| *n).collect();
        assert_eq!(three, ["session_repeat", "host_keeps_session", "session_flow"]);
        assert_eq!(LIVE_NAMES[Live::SessionRepeat as usize].0, "session_repeat");
        assert_eq!(LIVE_NAMES[Live::HostKeepsSession as usize].0, "host_keeps_session");
        assert_eq!(LIVE_NAMES[Live::SessionFlow as usize].0, "session_flow");
        assert!(live(Live::SessionRepeat) && live(Live::HostKeepsSession) && live(Live::SessionFlow));
    }

    /// The world-state-drift switches (docs/plans/2026-12-04/02-world-state-drift.md) are found under their own names
    /// and start on.
    #[test]
    fn the_drift_switches_sit_at_their_own_names() {
        let drift = [
            (Live::HeldFlags, "held_flags"),
            (Live::NetFlagsHome, "net_flags_home"),
            (Live::PickupFlags, "pickup_flags"),
            (Live::MapFlagsOnly, "map_flags_only"),
            (Live::ResetTempFlags, "reset_temp_flags"),
        ];
        for (which, name) in drift {
            assert_eq!(LIVE_NAMES[which as usize].0, name);
            assert!(LIVE_ON[which as usize].load(Ordering::Relaxed), "{name}");
        }
    }

    /// The build mismatch switch (docs/plans/2026-12-04/05-build-identity-licence-publish.md) is found under its own
    /// name and starts on.
    #[test]
    fn the_build_warning_switch_sits_at_its_own_name() {
        assert_eq!(LIVE_NAMES[Live::BuildWarning as usize].0, "build_warning");
        assert!(LIVE_ON[Live::BuildWarning as usize].load(Ordering::Relaxed));
    }

    /// The log privacy switch (docs/plans/2026-12-04/03-log-privacy.md) is found under its own name and starts on.
    #[test]
    fn the_log_privacy_switch_sits_at_its_own_name() {
        assert_eq!(LIVE_NAMES[Live::LogPrivacy as usize].0, "log_privacy");
        assert!(LIVE_ON[Live::LogPrivacy as usize].load(Ordering::Relaxed));
        assert!(live_log_privacy());
    }

    /// The pad picture switches (docs/plans/2026-12-04/06-playstation-button-icons.md) are found under their own
    /// names and start on.
    #[test]
    fn the_pad_switches_sit_at_their_own_names() {
        assert_eq!(LIVE_NAMES[Live::PadGlyphs as usize].0, "pad_glyphs");
        assert_eq!(LIVE_NAMES[Live::PadMenuEntries as usize].0, "pad_menu_entries");
        assert_eq!(LIVE_NAMES[Live::PadPictureProbe as usize].0, "pad_picture_probe");
        assert_eq!(Live::PadPictureProbe as usize, Live::PadGlyphs as usize + 2);
        assert!(live_pad_glyphs() && live_pad_menu_entries() && live_pad_picture_probe());
    }

    /// The scripted-death switches (docs/plans/2026-12-05/01-scripted-death-no-spectate.md) are found under their own
    /// names, sit together right after the pad switches, and start on.
    #[test]
    fn the_new_switches_sit_at_their_own_names() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(LIVE_NAMES[Live::FightNeedsBossHere as usize].0, "fight_needs_boss_here");
        assert_eq!(LIVE_NAMES[Live::SpectateCameraGuard as usize].0, "spectate_camera_guard");
        assert_eq!(Live::FightNeedsBossHere as usize, Live::PadPictureProbe as usize + 1);
        assert_eq!(Live::SpectateCameraGuard as usize, Live::FightNeedsBossHere as usize + 1);
        assert!(live_fight_needs_boss_here() && live_spectate_camera_guard());
    }

    /// The probe switches (docs/plans/2026-12-05/02-wall-and-door-probes.md) are found under their own names, sit
    /// together right after the scripted-death switches, and start on.
    #[test]
    fn the_probe_switches_sit_at_their_own_names() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        let probes = [
            (Live::DrawWatch, "draw_watch"),
            (Live::ObjactWatch, "objact_watch"),
            (Live::DoorWatch, "door_watch"),
            (Live::WallWatch, "wall_watch"),
            (Live::ScriptWatch, "script_watch"),
        ];
        assert_eq!(Live::DrawWatch as usize, Live::SpectateCameraGuard as usize + 1);
        for (i, (which, name)) in probes.iter().enumerate() {
            assert_eq!(*which as usize, Live::DrawWatch as usize + i, "{name}");
            assert_eq!(LIVE_NAMES[*which as usize].0, *name);
            assert!(live(*which), "{name}");
        }
        assert!(live_draw_watch() && live_objact_watch() && live_door_watch() && live_wall_watch() && live_script_watch());
    }

    /// The multiplayer wall switch (docs/plans/2026-12-05/03-white-walls.md) is found under its own name, sits right
    /// after the probe switches, and starts on.
    #[test]
    fn the_wall_switch_sits_at_its_own_name() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(LIVE_NAMES[Live::NoMultiplayWalls as usize].0, "no_multiplay_walls");
        assert_eq!(Live::NoMultiplayWalls as usize, Live::ScriptWatch as usize + 1);
        assert!(LIVE_ON[Live::NoMultiplayWalls as usize].load(Ordering::Relaxed));
        assert!(live_no_multiplay_walls());
        // Its text names the other switch the game's solo mode needs off too (review of 03, 2026-12-05).
        assert!(LIVE_NAMES[Live::NoMultiplayWalls as usize].1.contains("solo_items_spells"));
        assert_eq!(LIVE_NAMES[Live::SoloItemsSpells as usize].0, "solo_items_spells");
    }

    /// The cutscene end switches (docs/plans/2026-12-05b/01-cutscene-end-black-screen.md) are found under their own
    /// names, sit in order right after the wall switch, and start on.
    #[test]
    fn the_cutscene_end_switches_sit_at_their_own_names() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        let switches = [
            (Live::ResetAfterCutscene, "reset_after_cutscene"),
            (Live::EpilogBound, "epilog_bound"),
            (Live::FadeRescueAlone, "fade_rescue_alone"),
            (Live::EpilogWatch, "epilog_watch"),
            (Live::RecvPoolWatch, "recv_pool_watch"),
        ];
        assert_eq!(Live::ResetAfterCutscene as usize, Live::NoMultiplayWalls as usize + 1);
        for (i, (which, name)) in switches.iter().enumerate() {
            assert_eq!(*which as usize, Live::ResetAfterCutscene as usize + i, "{name}");
            assert_eq!(LIVE_NAMES[*which as usize].0, *name);
            assert!(LIVE_ON[*which as usize].load(Ordering::Relaxed), "{name}");
        }
        assert!(
            live_reset_after_cutscene() && live_epilog_bound() && live_fade_rescue_alone() && live_epilog_watch() && live_recv_pool_watch()
        );
        // The probes say they only log.
        assert!(LIVE_NAMES[Live::EpilogWatch as usize].1.starts_with("log only"));
        assert!(LIVE_NAMES[Live::RecvPoolWatch as usize].1.starts_with("log only"));
    }

    /// The guest prompt switch (docs/plans/2026-12-05b/02-guest-door-prompts.md) is found under its own name, sits right
    /// after the cutscene end switches, and starts on.
    #[test]
    fn the_guest_objacts_switch_sits_at_its_own_name() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(LIVE_NAMES[Live::GuestObjacts as usize].0, "guest_objacts");
        assert_eq!(Live::GuestObjacts as usize, Live::RecvPoolWatch as usize + 1);
        assert!(LIVE_ON[Live::GuestObjacts as usize].load(Ordering::Relaxed));
        assert!(live_guest_objacts());
        assert!(LIVE_NAMES[Live::GuestObjacts as usize].1.contains("guest_objacts.rs"));
    }

    /// The scripted loss switch (docs/plans/2026-12-05b/03-scripted-loss-return.md) is found under its own name, sits
    /// right after the guest prompt switch, and starts on.
    #[test]
    fn the_scripted_loss_switch_sits_at_its_own_name() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(LIVE_NAMES[Live::ScriptedLossEndsFight as usize].0, "scripted_loss_ends_fight");
        assert_eq!(Live::ScriptedLossEndsFight as usize, Live::GuestObjacts as usize + 1);
        assert!(LIVE_ON[Live::ScriptedLossEndsFight as usize].load(Ordering::Relaxed));
        assert!(live_scripted_loss_ends_fight());
        assert!(LIVE_NAMES[Live::ScriptedLossEndsFight as usize].1.contains("boss_rules.rs"));
    }

    /// The spectate timing switch (docs/plans/2026-12-05b/04-spectate-at-death-end.md) is found under its own name,
    /// sits right after the scripted loss switch, and starts on.
    #[test]
    fn the_spectate_at_death_end_switch_sits_at_its_own_name() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(LIVE_NAMES[Live::SpectateAtDeathEnd as usize].0, "spectate_at_death_end");
        assert_eq!(Live::SpectateAtDeathEnd as usize, Live::ScriptedLossEndsFight as usize + 1);
        assert!(LIVE_ON[Live::SpectateAtDeathEnd as usize].load(Ordering::Relaxed));
        assert!(live_spectate_at_death_end());
        assert!(LIVE_NAMES[Live::SpectateAtDeathEnd as usize].1.contains("boss_rules.rs"));
    }

    /// The Melina probe switch (docs/plans/2026-12-05b/05-melina-torrent-probes.md) is found under its own name, sits
    /// right after the spectate timing switch, and starts on.
    #[test]
    fn the_melina_watch_switch_sits_at_its_own_name() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(LIVE_NAMES[Live::MelinaWatch as usize].0, "melina_watch");
        assert_eq!(Live::MelinaWatch as usize, Live::SpectateAtDeathEnd as usize + 1);
        assert!(LIVE_ON[Live::MelinaWatch as usize].load(Ordering::Relaxed));
        assert!(live_melina_watch());
        assert!(LIVE_NAMES[Live::MelinaWatch as usize].1.contains("talk_sync.rs"));
    }

    /// The two switches of spec 06 (docs/plans/2026-12-05b/06-session-side-fixes.md) are found under their own names,
    /// sit right after the Melina probe switch, and start on; the table ends with them under this batch's last stamp.
    #[test]
    fn the_session_side_switches_sit_at_their_own_names() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert!(LIVE_NAMES.len() > Live::ForwardPriority as usize);
        assert_eq!(LIVE_NAMES[Live::TalkOnce as usize].0, "talk_once");
        assert_eq!(LIVE_NAMES[Live::ForwardPriority as usize].0, "forward_priority");
        assert_eq!(Live::TalkOnce as usize, Live::MelinaWatch as usize + 1);
        assert_eq!(Live::ForwardPriority as usize, Live::TalkOnce as usize + 1);
        assert!(LIVE_ON[Live::TalkOnce as usize].load(Ordering::Relaxed));
        assert!(LIVE_ON[Live::ForwardPriority as usize].load(Ordering::Relaxed));
        assert!(live_talk_once() && live_forward_priority());
        assert!(LIVE_NAMES[Live::TalkOnce as usize].1.contains("talk_sync.rs"));
        assert!(LIVE_NAMES[Live::ForwardPriority as usize].1.contains("forward.rs"));
    }

    /// docs/plans/2026-12-06/02-revive-remote-players.md: `revive_players` sits right after build 21's last switch, at index
    /// 123, under its own name, and starts on (the table's end and the stamp are pinned by the newest switch's test).
    #[test]
    fn revive_players_sits_after_forward_priority() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::RevivePlayers as usize, Live::ForwardPriority as usize + 1);
        assert_eq!(Live::RevivePlayers as usize, 123);
        assert_eq!(LIVE_NAMES[Live::RevivePlayers as usize].0, "revive_players");
        assert!(LIVE_NAMES[Live::RevivePlayers as usize].1.contains("revive_players.rs"));
        assert!(LIVE_ON[Live::RevivePlayers as usize].load(Ordering::Relaxed));
        assert!(live_revive_players());
        assert!(LIVE_NAMES.len() > Live::RevivePlayers as usize);
    }

    /// docs/plans/2026-12-06/03-horse-after-join-probe.md: `horse_origin_probe` sits right after `revive_players`, at
    /// index 124, under its own name, and starts on (the table's end and the stamp are pinned by the newest switch's test).
    #[test]
    fn horse_origin_probe_sits_after_revive_players() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::HorseOriginProbe as usize, Live::RevivePlayers as usize + 1);
        assert_eq!(Live::HorseOriginProbe as usize, 124);
        assert_eq!(LIVE_NAMES[Live::HorseOriginProbe as usize].0, "horse_origin_probe");
        assert!(LIVE_NAMES[Live::HorseOriginProbe as usize].1.contains("horse_watch.rs"));
        assert!(LIVE_ON[Live::HorseOriginProbe as usize].load(Ordering::Relaxed));
        assert!(live_horse_origin_probe());
    }

    /// docs/plans/2026-12-06/04-smooth-partner-movement.md: `smooth_partner` (on) and `smooth_partner_more` (off) sit right
    /// after spec 03's `horse_origin_probe`, under their own names (the table's end and the stamp are pinned by the newest switch's test).
    #[test]
    fn the_smooth_partner_switches_sit_after_horse_origin_probe() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::SmoothPartner as usize, Live::HorseOriginProbe as usize + 1);
        assert_eq!(Live::SmoothPartnerMore as usize, Live::SmoothPartner as usize + 1);
        assert_eq!(LIVE_NAMES[Live::SmoothPartner as usize].0, "smooth_partner");
        assert_eq!(LIVE_NAMES[Live::SmoothPartnerMore as usize].0, "smooth_partner_more");
        assert!(LIVE_NAMES[Live::SmoothPartner as usize].1.contains("partner_motion.rs"));
        assert!(LIVE_NAMES[Live::SmoothPartnerMore as usize].1.contains("partner_motion.rs"));
        assert!(LIVE_ON[Live::SmoothPartner as usize].load(Ordering::Relaxed));
        assert!(!LIVE_ON[Live::SmoothPartnerMore as usize].load(Ordering::Relaxed));
        assert!(live_smooth_partner() && !live_smooth_partner_more());
    }

    /// docs/plans/2026-12-06/05-stamina-death-debuff.md: `debuff_skip_scripted_loss`, `emaciation_tenth` and
    /// `stamina_watch` sit right after spec 04's `smooth_partner_more`, in that order, under their own names, and start
    /// on (`debuff_messages` follows them; the table's end and the stamp are pinned by the newest switch's test).
    #[test]
    fn the_stamina_switches_sit_after_smooth_partner_more() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::DebuffSkipScriptedLoss as usize, Live::SmoothPartnerMore as usize + 1);
        assert_eq!(Live::EmaciationTenth as usize, Live::DebuffSkipScriptedLoss as usize + 1);
        assert_eq!(Live::StaminaWatch as usize, Live::EmaciationTenth as usize + 1);
        for (which, name, file) in [
            (Live::DebuffSkipScriptedLoss, "debuff_skip_scripted_loss", "death_debuffs.rs"),
            (Live::EmaciationTenth, "emaciation_tenth", "death_debuffs.rs"),
            (Live::StaminaWatch, "stamina_watch", "solo_rules.rs"),
        ] {
            assert_eq!(LIVE_NAMES[which as usize].0, name);
            assert!(LIVE_NAMES[which as usize].1.contains(file), "{name}");
            assert!(LIVE_ON[which as usize].load(Ordering::Relaxed), "{name} starts on");
        }
        assert!(live_debuff_skip_scripted_loss() && live_emaciation_tenth() && live_stamina_watch());
    }

    /// Spec 05 review: `debuff_messages` sits right after `stamina_watch` and starts on (the table's end and the stamp are pinned by the newest switch's test).
    #[test]
    fn debuff_messages_sits_after_stamina_watch() {
        assert_eq!(Live::DebuffMessages as usize, Live::StaminaWatch as usize + 1);
        assert_eq!(LIVE_NAMES[Live::DebuffMessages as usize].0, "debuff_messages");
        assert!(LIVE_NAMES[Live::DebuffMessages as usize].1.contains("death_debuffs.rs"));
        assert!(LIVE_ON[Live::DebuffMessages as usize].load(Ordering::Relaxed));
        assert!(live_debuff_messages());
    }

    /// docs/plans/2026-12-06/06-melina-shared-outcome.md: `melina_share` sits right after spec 05's `debuff_messages`,
    /// under its own name, and starts on (the table's end and the stamp are pinned by the newest switch's test).
    #[test]
    fn melina_share_sits_after_debuff_messages() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::MelinaShare as usize, Live::DebuffMessages as usize + 1);
        assert_eq!(LIVE_NAMES[Live::MelinaShare as usize].0, "melina_share");
        assert!(LIVE_NAMES[Live::MelinaShare as usize].1.contains("flag_sync.rs"));
        assert!(LIVE_ON[Live::MelinaShare as usize].load(Ordering::Relaxed));
        assert!(live_melina_share());
        assert!(LIVE_NAMES[Live::MelinaWatch as usize].1.contains("the grace talk object"));
    }

    /// docs/plans/2026-12-06/07-boss-talk-and-echo.md: the four talk switches sit right after spec 06's `melina_share`,
    /// in this order, under their own names, and start on (the table's end and the stamp are pinned by the newest switch's test).
    #[test]
    fn the_boss_talk_switches_sit_after_melina_share() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::BossTalkLocal as usize, Live::MelinaShare as usize + 1);
        assert_eq!(Live::TalkNoEcho as usize, Live::BossTalkLocal as usize + 1);
        assert_eq!(Live::BossDeathLineQuiet as usize, Live::TalkNoEcho as usize + 1);
        assert_eq!(Live::TalkWatch as usize, Live::BossDeathLineQuiet as usize + 1);
        for (which, name) in [
            (Live::BossTalkLocal, "boss_talk_local"),
            (Live::TalkNoEcho, "talk_no_echo"),
            (Live::BossDeathLineQuiet, "boss_death_line_quiet"),
            (Live::TalkWatch, "talk_watch"),
        ] {
            assert_eq!(LIVE_NAMES[which as usize].0, name);
            assert!(LIVE_NAMES[which as usize].1.contains("talk_sync.rs"));
            assert!(LIVE_ON[which as usize].load(Ordering::Relaxed));
        }
        assert!(live_boss_talk_local() && live_talk_no_echo() && live_boss_death_line_quiet() && live_talk_watch());
    }

    /// docs/plans/2026-12-06/08-npc-ghost-look.md: `npc_plain_look` sits right after spec 07's `talk_watch`, under its
    /// own name, and starts on (the table's end and the stamp are pinned by the newest switch's test). `npc_solo_look` keeps its place and says it only logs now.
    #[test]
    fn npc_plain_look_sits_after_talk_watch() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::NpcPlainLook as usize, Live::TalkWatch as usize + 1);
        assert_eq!(LIVE_NAMES[Live::NpcPlainLook as usize].0, "npc_plain_look");
        assert!(LIVE_NAMES[Live::NpcPlainLook as usize].1.contains("solo_rules.rs"));
        assert!(LIVE_ON[Live::NpcPlainLook as usize].load(Ordering::Relaxed));
        assert!(live(Live::NpcPlainLook));
        // The retired rewrite's switch: same index, same name, log only.
        assert_eq!(Live::NpcSoloLook as usize, 37);
        assert_eq!(LIVE_NAMES[Live::NpcSoloLook as usize].0, "npc_solo_look");
        assert!(LIVE_NAMES[Live::NpcSoloLook as usize].1.starts_with("log only"));
        assert!(LIVE_NAMES[Live::NpcSoloLook as usize].1.contains("wander-ghost fields to each NPC's look line"));
    }

    /// docs/plans/2026-12-06/09-summon-signs-probe.md: `sign_watch` comes right after spec 08's `npc_plain_look` under its
    /// own name and starts on (the table's end and the stamp are pinned by the newest switch's test).
    #[test]
    fn sign_watch_sits_after_npc_plain_look() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::SignWatch as usize, Live::NpcPlainLook as usize + 1);
        assert_eq!(LIVE_NAMES[Live::SignWatch as usize].0, "sign_watch");
        assert!(LIVE_NAMES[Live::SignWatch as usize].1.contains("sign_watch.rs"));
        assert!(LIVE_NAMES[Live::SignWatch as usize].1.contains("flag_sync.rs"));
        assert!(LIVE_ON[Live::SignWatch as usize].load(Ordering::Relaxed));
        assert!(live_sign_watch());
        // Off in a current switch file means no hooks at start; an older file or no line means on.
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nsign_watch = off\n");
        assert_eq!(live_file_value(&file, "sign_watch"), Some(false));
        assert_eq!(live_file_value("# [defaults 2026-12-06a]\nsign_watch = off\n", "sign_watch"), None);
    }

    /// docs/plans/2026-12-06/10-torrent-ready-sooner.md: `quick_wanted_reply` and `horse_sync_nudge` sit right after
    /// spec 09's `sign_watch`, in that order, under their own names, and start on (the table's end and the stamp are pinned by the newest switch's test).
    #[test]
    fn the_torrent_switches_sit_after_sign_watch() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::QuickWantedReply as usize, Live::SignWatch as usize + 1);
        assert_eq!(Live::HorseSyncNudge as usize, Live::QuickWantedReply as usize + 1);
        assert_eq!(LIVE_NAMES[Live::QuickWantedReply as usize].0, "quick_wanted_reply");
        assert_eq!(LIVE_NAMES[Live::HorseSyncNudge as usize].0, "horse_sync_nudge");
        assert!(LIVE_NAMES[Live::QuickWantedReply as usize].1.contains("join_speed.rs"));
        assert!(LIVE_NAMES[Live::HorseSyncNudge as usize].1.contains("horse_watch.rs"));
        assert!(LIVE_ON[Live::QuickWantedReply as usize].load(Ordering::Relaxed));
        assert!(LIVE_ON[Live::HorseSyncNudge as usize].load(Ordering::Relaxed));
        assert!(live_quick_wanted_reply() && live_horse_sync_nudge());
    }

    /// docs/plans/2026-12-06/11-spectate-skill-box.md: `spectate_skill` sits right after spec 10's `horse_sync_nudge`,
    /// under its own name, and starts on (the table's end and the stamp are pinned by the newest switch's test).
    #[test]
    fn spectate_skill_sits_after_horse_sync_nudge() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::SpectateSkill as usize, Live::HorseSyncNudge as usize + 1);
        assert_eq!(LIVE_NAMES[Live::SpectateSkill as usize].0, "spectate_skill");
        assert!(LIVE_NAMES[Live::SpectateSkill as usize].1.contains("spectate_items.rs"));
        assert!(LIVE_ON[Live::SpectateSkill as usize].load(Ordering::Relaxed));
        assert!(live_spectate_skill());
    }

    /// docs/plans/2026-12-06/12-grace-after-leave-probe.md: `leave_watch` (a probe, on) comes right after spec 11's
    /// `spectate_skill` (the table's end and the stamp are pinned by the newest switch's test).
    #[test]
    fn leave_watch_sits_after_spectate_skill() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::LeaveWatch as usize, Live::SpectateSkill as usize + 1);
        assert_eq!(LIVE_NAMES[Live::LeaveWatch as usize].0, "leave_watch");
        assert!(LIVE_NAMES[Live::LeaveWatch as usize].1.starts_with("log only"));
        assert!(LIVE_NAMES[Live::LeaveWatch as usize].1.contains("leave_watch.rs"));
        assert!(LIVE_ON[Live::LeaveWatch as usize].load(Ordering::Relaxed));
        assert!(live(Live::LeaveWatch));
    }

    /// docs/plans/2026-12-06/13-session-side-fixes.md: `no_grace_gift_copy` and `os_check_budget` sit right after spec
    /// 12's `leave_watch`, in that order, under their own names, and start on (the table's end and the stamp are pinned by
    /// the newest switch's test, `melina_share_guest_first_sits_after_os_check_budget`).
    #[test]
    fn grace_gift_and_os_budget_sit_after_leave_watch() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::NoGraceGiftCopy as usize, Live::LeaveWatch as usize + 1);
        assert_eq!(Live::OsCheckBudget as usize, Live::NoGraceGiftCopy as usize + 1);
        assert_eq!(LIVE_NAMES[Live::NoGraceGiftCopy as usize].0, "no_grace_gift_copy");
        assert_eq!(LIVE_NAMES[Live::OsCheckBudget as usize].0, "os_check_budget");
        assert!(LIVE_NAMES[Live::NoGraceGiftCopy as usize].1.contains("flag_sync.rs"));
        assert!(LIVE_NAMES[Live::OsCheckBudget as usize].1.contains("door_watch.rs"));
        assert!(LIVE_ON[Live::NoGraceGiftCopy as usize].load(Ordering::Relaxed));
        assert!(LIVE_ON[Live::OsCheckBudget as usize].load(Ordering::Relaxed));
        assert!(live_no_grace_gift_copy() && live_os_check_budget());
        assert_eq!(Live::OsCheckBudget as usize, 143);
    }

    /// docs/plans/2026-12-06/06-melina-shared-outcome.md, "Owner decision 2 reversed": `melina_share_guest_first` sits
    /// right after spec 13's `os_check_budget` under its own name and starts on (the table's end and the stamp are pinned
    /// by the newest switch's test, `hook_timing_sits_after_death_move_follows`).
    #[test]
    fn melina_share_guest_first_sits_after_os_check_budget() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::MelinaShareGuestFirst as usize, Live::OsCheckBudget as usize + 1);
        assert_eq!(LIVE_NAMES[Live::MelinaShareGuestFirst as usize].0, "melina_share_guest_first");
        assert!(LIVE_NAMES[Live::MelinaShareGuestFirst as usize].1.contains("flag_sync.rs"));
        assert!(LIVE_NAMES[Live::MelinaShareGuestFirst as usize].1.starts_with("with melina_share"));
        assert!(LIVE_ON[Live::MelinaShareGuestFirst as usize].load(Ordering::Relaxed));
        assert!(live_melina_share_guest_first() && live_melina_share());
        assert_eq!(Live::MelinaShareGuestFirst as usize, 144);
    }

    /// docs/plans/2026-12-07b/01-rejoin-without-restart.md: `rejoin_watch` sits right after build 22's last switch
    /// `melina_share_guest_first` under its own name, is log only and starts on (index 145). Its own build ended the
    /// table with it under the stamp `[defaults 2026-12-07a]`; the batch's merge moved the table's end and the exact
    /// stamp to the newest switch's test.
    #[test]
    fn rejoin_watch_sits_after_melina_share_guest_first() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::RejoinWatch as usize, Live::MelinaShareGuestFirst as usize + 1);
        assert_eq!(LIVE_NAMES[Live::RejoinWatch as usize].0, "rejoin_watch");
        assert!(LIVE_NAMES[Live::RejoinWatch as usize].1.starts_with("log only"));
        assert!(LIVE_NAMES[Live::RejoinWatch as usize].1.contains("session_probe.rs, coop.rs, steam.rs"));
        assert!(LIVE_ON[Live::RejoinWatch as usize].load(Ordering::Relaxed));
        assert!(live_rejoin_watch());
        assert_eq!(Live::RejoinWatch as usize, 145);
        // Review: the entry hooks follow the switch file read at install (rejoin_watch_off_at_start), not LIVE_ON, which
        // still holds the built-in default then. Off in a current file keeps them out; an older file or no line: in.
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nrejoin_watch = off\n");
        assert_eq!(live_file_value(&file, LIVE_NAMES[Live::RejoinWatch as usize].0), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "rejoin_watch"), None);
        assert_eq!(live_file_value("# [defaults 2026-12-06m]\nrejoin_watch = off\n", "rejoin_watch"), None, "older defaults");
    }

    /// docs/plans/2026-12-07b/02-boss-clear-keeps-session.md: `boss_clear_stays`, `unread_guard` and `boss_clear_watch`
    /// sit right after spec 01's `rejoin_watch` (the batch's merge order), in that order, under their own names, and start
    /// on (indices 146-148). They ended the table under the stamp `[defaults 2026-12-07b]` in the merge until spec 03; the
    /// newest switch's test now pins the table's end and the exact stamp.
    #[test]
    fn boss_clear_switches_sit_after_rejoin_watch() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::BossClearStays as usize, Live::RejoinWatch as usize + 1);
        assert_eq!(Live::UnreadGuard as usize, Live::BossClearStays as usize + 1);
        assert_eq!(Live::BossClearWatch as usize, Live::UnreadGuard as usize + 1);
        assert_eq!(LIVE_NAMES[Live::BossClearStays as usize].0, "boss_clear_stays");
        assert_eq!(LIVE_NAMES[Live::UnreadGuard as usize].0, "unread_guard");
        assert_eq!(LIVE_NAMES[Live::BossClearWatch as usize].0, "boss_clear_watch");
        assert!(LIVE_NAMES[Live::BossClearStays as usize].1.contains("boss_clear.rs"));
        assert!(LIVE_NAMES[Live::UnreadGuard as usize].1.contains("net_watch.rs"));
        assert!(LIVE_NAMES[Live::BossClearWatch as usize].1.starts_with("log only"));
        for which in [Live::BossClearStays, Live::UnreadGuard, Live::BossClearWatch] {
            assert!(LIVE_ON[which as usize].load(Ordering::Relaxed));
        }
        assert!(live_boss_clear_stays() && live_unread_guard() && live_boss_clear_watch());
        assert_eq!(Live::BossClearStays as usize, 146);
    }

    /// docs/plans/2026-12-07b/03-death-restart-never-skipped.md: `death_restart_runs` and `death_move_follows` sit right
    /// after spec 02's `boss_clear_watch` (the batch's merge order), in that order, under their own names, and start
    /// on (indices 149-150). They ended the table under the stamp `[defaults 2026-12-07c]` in the merge until spec 04;
    /// the newest switch's test now pins the table's end and the exact stamp.
    #[test]
    fn death_restart_switches_sit_after_boss_clear_watch() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::DeathRestartRuns as usize, Live::BossClearWatch as usize + 1);
        assert_eq!(Live::DeathMoveFollows as usize, Live::DeathRestartRuns as usize + 1);
        assert_eq!(LIVE_NAMES[Live::DeathRestartRuns as usize].0, "death_restart_runs");
        assert_eq!(LIVE_NAMES[Live::DeathMoveFollows as usize].0, "death_move_follows");
        assert!(LIVE_NAMES[Live::DeathRestartRuns as usize].1.contains("respawn_target.rs"));
        assert!(LIVE_NAMES[Live::DeathMoveFollows as usize].1.contains("follow_host.rs"));
        assert!(LIVE_ON[Live::DeathRestartRuns as usize].load(Ordering::Relaxed));
        assert!(LIVE_ON[Live::DeathMoveFollows as usize].load(Ordering::Relaxed));
        assert!(live_death_restart_runs() && live_death_move_follows());
        assert_eq!(Live::DeathRestartRuns as usize, 149);
    }

    /// Review of spec 2026-12-07b/03 (finding 1): the death sites are checked in `install` before any hook goes onto
    /// their functions. boss_rules hooks the phantom death go-home's entry (its "death step (guest)"); read after that
    /// hook, the entry check failed on every run and signal (a) was off for both sites.
    #[test]
    fn the_death_sites_are_checked_before_any_hook() {
        let src = include_str!("solo_rules.rs");
        let install = src.find("pub fn install(config").expect("install");
        let check = install + src[install..].find("    check_death_sites(base);").expect("the check in install");
        let base_known = install + src[install..].find("IMAGE_BASE.store(base, Ordering::Relaxed);").expect("base");
        assert!(base_known < check);
        for hook in ["crate::boss_rules::install(base);", "install_retn(", "crate::travel::install(base);"] {
            let at = install + src[install..].find(hook).expect(hook);
            assert!(check < at, "{hook} comes before the death sites' check");
        }
        // Only once in install.
        let end = install + src[install..].find("\nfn ").expect("next fn");
        assert_eq!(src[install..end].matches("check_death_sites(base);").count(), 1);
    }

    /// docs/plans/2026-12-07b/04-session-side-fixes.md item 1: `hook_timing` sits right after spec 03's
    /// `death_move_follows` (the batch's merge order) under its own name, is log only and starts on (the table's end and
    /// the stamp moved to spec 05's switches, `join_rebuild_sits_after_send_auto_restart`).
    #[test]
    fn hook_timing_sits_after_death_move_follows() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::HookTiming as usize, Live::DeathMoveFollows as usize + 1);
        assert_eq!(LIVE_NAMES[Live::HookTiming as usize].0, "hook_timing");
        assert!(LIVE_NAMES[Live::HookTiming as usize].1.starts_with("log only"));
        assert!(LIVE_NAMES[Live::HookTiming as usize].1.contains("net_watch.rs"));
        assert!(LIVE_ON[Live::HookTiming as usize].load(Ordering::Relaxed));
        assert!(live_hook_timing());
        assert_eq!(Live::HookTiming as usize, 151);
    }

    /// Cross review of the merged batch: `veto_levers_own_calls` sits right after `hook_timing` and `send_auto_restart`
    /// after it, both behaviour switches (not "log only") that start on (the table's end and the stamp moved to spec 05's
    /// switches, `join_rebuild_sits_after_send_auto_restart`).
    #[test]
    fn send_auto_restart_follows_veto_levers_own_calls() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::VetoLeversOwnCalls as usize, Live::HookTiming as usize + 1);
        assert_eq!(Live::SendAutoRestart as usize, Live::VetoLeversOwnCalls as usize + 1);
        assert_eq!(LIVE_NAMES[Live::VetoLeversOwnCalls as usize].0, "veto_levers_own_calls");
        assert_eq!(LIVE_NAMES[Live::SendAutoRestart as usize].0, "send_auto_restart");
        assert!(LIVE_NAMES[Live::VetoLeversOwnCalls as usize].1.contains("session_probe.rs"));
        assert!(LIVE_NAMES[Live::SendAutoRestart as usize].1.contains("steam.rs"));
        for which in [Live::VetoLeversOwnCalls, Live::SendAutoRestart] {
            assert!(!LIVE_NAMES[which as usize].1.starts_with("log only"));
            assert!(LIVE_ON[which as usize].load(Ordering::Relaxed));
        }
        assert!(live_veto_levers_own_calls());
        assert!(live_send_auto_restart());
        assert_eq!(Live::SendAutoRestart as usize, 153);
    }

    /// docs/plans/2026-12-07b/05-rejoin-in-place-game.md: `join_rebuild` sits right after `send_auto_restart` and
    /// `host_repair` after it, both behaviour switches (not "log only") that start on (the table's end and the stamp
    /// moved to spec 06's switches, `rejoin_retry_ends_the_table`).
    #[test]
    fn join_rebuild_sits_after_send_auto_restart() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::JoinRebuild as usize, Live::SendAutoRestart as usize + 1);
        assert_eq!(Live::HostRepair as usize, Live::JoinRebuild as usize + 1);
        assert_eq!(LIVE_NAMES[Live::JoinRebuild as usize].0, "join_rebuild");
        assert_eq!(LIVE_NAMES[Live::HostRepair as usize].0, "host_repair");
        for which in [Live::JoinRebuild, Live::HostRepair] {
            assert!(LIVE_NAMES[which as usize].1.contains("session_probe.rs"));
            assert!(!LIVE_NAMES[which as usize].1.starts_with("log only"));
            assert!(LIVE_ON[which as usize].load(Ordering::Relaxed));
        }
        assert!(live_join_rebuild());
        assert!(live_host_repair());
        assert_eq!(Live::JoinRebuild as usize, 154);
        assert_eq!(Live::HostRepair as usize, 155);
    }

    /// docs/plans/2026-12-07b/06-rejoin-in-place-link.md: `link_lifecycle` sits right after spec 05's `host_repair`, a
    /// behaviour switch (not "log only") that starts on.
    #[test]
    fn link_lifecycle_sits_after_host_repair() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::LinkLifecycle as usize, Live::HostRepair as usize + 1);
        assert_eq!(LIVE_NAMES[Live::LinkLifecycle as usize].0, "link_lifecycle");
        let what = LIVE_NAMES[Live::LinkLifecycle as usize].1;
        assert!(what.contains("coop.rs") && what.contains("steam.rs") && what.contains("drive_p2p"));
        assert!(!what.starts_with("log only"));
        assert!(LIVE_ON[Live::LinkLifecycle as usize].load(Ordering::Relaxed));
        assert!(live_link_lifecycle());
        assert_eq!(Live::LinkLifecycle as usize, 156);
    }

    /// Same spec: `rejoin_retry` sits right after `link_lifecycle`, a behaviour switch that starts on; it ended the
    /// table under the stamp `[defaults 2026-12-07g]` until build 24's switches (158-183) followed it. The table's end
    /// and the exact stamp are pinned by the newest switch's test, `guest_team_as_host_ends_the_table`.
    #[test]
    fn rejoin_retry_sits_after_link_lifecycle() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::RejoinRetry as usize, Live::LinkLifecycle as usize + 1);
        assert_eq!(LIVE_NAMES[Live::RejoinRetry as usize].0, "rejoin_retry");
        let what = LIVE_NAMES[Live::RejoinRetry as usize].1;
        assert!(what.contains("auto_session.rs") && what.contains("session_flow.rs"));
        assert!(!what.starts_with("log only"));
        assert!(LIVE_ON[Live::RejoinRetry as usize].load(Ordering::Relaxed));
        assert!(live_rejoin_retry());
        assert_eq!(Live::RejoinRetry as usize, 157);
    }

    /// Spec 2026-12-07c/01: `session_drop_watch` sits right after `rejoin_retry` (158, stamp `[defaults 2026-12-07h]`),
    /// a log-only switch that starts on (named when it ended the table in its own copy; the table's end and the exact
    /// stamp are pinned by the newest switch's test, `guest_team_as_host_ends_the_table`).
    #[test]
    fn session_drop_watch_ends_the_table() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::SessionDropWatch as usize, Live::RejoinRetry as usize + 1);
        assert_eq!(LIVE_NAMES[Live::SessionDropWatch as usize].0, "session_drop_watch");
        let what = LIVE_NAMES[Live::SessionDropWatch as usize].1;
        assert!(what.starts_with("log only") && what.contains("session_probe.rs"));
        assert!(LIVE_ON[Live::SessionDropWatch as usize].load(Ordering::Relaxed));
        assert!(live_session_drop_watch());
        assert_eq!(Live::SessionDropWatch as usize, 158);
    }

    /// docs/plans/2026-12-07c/02-guest-fog-and-boss-intro.md: `intro_keeps_world` and then `guest_fog_follow` sit right
    /// after `session_drop_watch` (159 and 160, stamp `[defaults 2026-12-07i]`), behaviour switches (not "log only")
    /// that start on (named when they ended the table in their own copy; the table's end and the exact stamp are pinned
    /// by the newest switch's test, `guest_team_as_host_ends_the_table`).
    #[test]
    fn guest_fog_follow_ends_the_table() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::IntroKeepsWorld as usize, Live::SessionDropWatch as usize + 1);
        assert_eq!(Live::GuestFogFollow as usize, Live::IntroKeepsWorld as usize + 1);
        assert_eq!(LIVE_NAMES[Live::IntroKeepsWorld as usize].0, "intro_keeps_world");
        assert_eq!(LIVE_NAMES[Live::GuestFogFollow as usize].0, "guest_fog_follow");
        for which in [Live::IntroKeepsWorld, Live::GuestFogFollow] {
            let what = LIVE_NAMES[which as usize].1;
            assert!(what.contains("solo_feel.rs") && what.contains("solo_rules.rs"));
            assert!(!what.starts_with("log only"));
            assert!(LIVE_ON[which as usize].load(Ordering::Relaxed));
            assert!(live(which));
        }
        assert_eq!(Live::GuestFogFollow as usize, 160);
    }

    /// docs/plans/2026-12-07c/03-boss-starts-for-either-player.md: `boss_start_any_player` sits right after
    /// `guest_fog_follow` (161, stamp `[defaults 2026-12-07j]`), a behaviour switch that starts on (named when it ended
    /// the table in its own copy; the table's end and the exact stamp are pinned by the newest switch's test,
    /// `guest_team_as_host_ends_the_table`).
    #[test]
    fn boss_start_any_player_ends_the_table() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::BossStartAnyPlayer as usize, Live::GuestFogFollow as usize + 1);
        assert_eq!(LIVE_NAMES[Live::BossStartAnyPlayer as usize].0, "boss_start_any_player");
        let what = LIVE_NAMES[Live::BossStartAnyPlayer as usize].1;
        assert!(what.contains("boss_start.rs") && what.contains("waits"));
        assert!(!what.starts_with("log only"));
        assert!(LIVE_ON[Live::BossStartAnyPlayer as usize].load(Ordering::Relaxed));
        assert!(live_boss_start_any_player());
        assert_eq!(Live::BossStartAnyPlayer as usize, 161);
    }

    /// docs/plans/2026-12-07c/04-boss-targets-probe.md: `boss_target_watch`, `boss_retarget` and `guest_in_battle`
    /// follow `boss_start_any_player` in that order (162-164, stamp `[defaults 2026-12-07k]`) and start on;
    /// `guest_in_battle` is reserved (R2 named no game setter for the player's battle state; PORT item 129). Named when
    /// it ended the table in its own copy; the table's end and the exact stamp are pinned by the newest switch's test,
    /// `guest_team_as_host_ends_the_table`.
    #[test]
    fn guest_in_battle_ends_the_table() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::BossTargetWatch as usize, Live::BossStartAnyPlayer as usize + 1);
        assert_eq!(Live::BossRetarget as usize, Live::BossTargetWatch as usize + 1);
        assert_eq!(Live::GuestInBattle as usize, Live::BossRetarget as usize + 1);
        assert_eq!(LIVE_NAMES[Live::BossTargetWatch as usize].0, "boss_target_watch");
        assert_eq!(LIVE_NAMES[Live::BossRetarget as usize].0, "boss_retarget");
        assert_eq!(LIVE_NAMES[Live::GuestInBattle as usize].0, "guest_in_battle");
        assert!(LIVE_NAMES[Live::BossTargetWatch as usize].1.starts_with("probe:"));
        assert!(LIVE_NAMES[Live::BossRetarget as usize].1.contains("boss_watch.rs"));
        assert_eq!(LIVE_NAMES[Live::GuestInBattle as usize].1, "reserved: not built in build 24 (see PORT item 129)");
        for which in [Live::BossTargetWatch, Live::BossRetarget, Live::GuestInBattle] {
            assert!(LIVE_ON[which as usize].load(Ordering::Relaxed));
        }
        assert!(live_boss_target_watch() && live_boss_retarget());
        assert_eq!(Live::GuestInBattle as usize, 164);
    }

    /// docs/plans/2026-12-07c/05-boss-wipe-and-grace.md: its four switches sit right after `guest_in_battle` in that
    /// order (165-168, stamp `[defaults 2026-12-07l]`), each on; `grace_gate_watch` is a probe and `grace_gate_clear`
    /// is reserved (research named no gate, PORT item 130). Named when they ended the table in their own copy; the
    /// table's end and the exact stamp are pinned by the newest switch's test,
    /// `guest_team_as_host_ends_the_table`.
    #[test]
    fn wipe_and_grace_switches_end_the_table() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::WipeResetFirst as usize, Live::GuestInBattle as usize + 1);
        assert_eq!(Live::GraceGateWatch as usize, Live::WipeResetFirst as usize + 1);
        assert_eq!(Live::HoldByPlace as usize, Live::GraceGateWatch as usize + 1);
        assert_eq!(Live::GraceGateClear as usize, Live::HoldByPlace as usize + 1);
        let names = [
            (Live::WipeResetFirst, "wipe_reset_first", "flag_sync.rs"),
            (Live::GraceGateWatch, "grace_gate_watch", "leave_watch.rs"),
            (Live::HoldByPlace, "hold_by_place", "respawn_target.rs"),
            (Live::GraceGateClear, "grace_gate_clear", "PORT items 130 and 187"),
        ];
        for (which, name, file) in names {
            assert_eq!(LIVE_NAMES[which as usize].0, name);
            assert!(LIVE_NAMES[which as usize].1.contains(file), "{name}");
            assert!(LIVE_ON[which as usize].load(Ordering::Relaxed), "{name}");
        }
        assert!(LIVE_NAMES[Live::GraceGateWatch as usize].1.starts_with("probe:"));
        assert_eq!(LIVE_NAMES[Live::GraceGateClear as usize].1, "reserved: answered by kept_guest_prompts (see PORT items 130 and 187)");
        assert!(live_wipe_reset_first() && live_grace_gate_watch() && live_hold_by_place() && live_grace_gate_clear());
        assert_eq!(Live::GraceGateClear as usize, 168);
    }

    /// docs/plans/2026-12-07c/06-one-reward-popup-at-a-time.md: `award_one_at_a_time` right after `grace_gate_clear`,
    /// reserved (its research stopped the hold: it starts on and gates nothing), then the probe `item_dialog_watch`, on
    /// (169-170, stamp `[defaults 2026-12-07m]`). Named when it ended the table in its own copy; the table's end and
    /// the exact stamp are pinned by the newest switch's test, `guest_team_as_host_ends_the_table`.
    #[test]
    fn item_dialog_watch_ends_the_table() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::AwardOneAtATime as usize, Live::GraceGateClear as usize + 1);
        assert_eq!(Live::ItemDialogWatch as usize, Live::AwardOneAtATime as usize + 1);
        assert_eq!(LIVE_NAMES[Live::AwardOneAtATime as usize].0, "award_one_at_a_time");
        assert_eq!(LIVE_NAMES[Live::AwardOneAtATime as usize].1, "reserved: answered by kept_guest_prompts (see PORT items 131 and 187)");
        assert!(LIVE_ON[Live::AwardOneAtATime as usize].load(Ordering::Relaxed));
        assert_eq!(LIVE_NAMES[Live::ItemDialogWatch as usize].0, "item_dialog_watch");
        let what = LIVE_NAMES[Live::ItemDialogWatch as usize].1;
        assert!(what.starts_with("probe") && what.contains("item_popup.rs") && what.contains("boss_clear.rs"));
        assert!(LIVE_ON[Live::ItemDialogWatch as usize].load(Ordering::Relaxed));
        assert!(live_item_dialog_watch());
        assert_eq!(Live::ItemDialogWatch as usize, 170);
    }

    /// docs/plans/2026-12-07c/07-melina-on-both-screens.md: `melina_mirror` and `roundtable_trip` follow
    /// `item_dialog_watch` (171-172, stamp `[defaults 2026-12-07n]`), two behaviour switches that start on. Named when
    /// it ended the table in its own copy; the table's end and the exact stamp are pinned by the newest switch's test,
    /// `guest_team_as_host_ends_the_table`.
    #[test]
    fn roundtable_trip_ends_the_table() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::MelinaMirror as usize, Live::ItemDialogWatch as usize + 1);
        assert_eq!(Live::RoundtableTrip as usize, Live::MelinaMirror as usize + 1);
        assert_eq!(LIVE_NAMES[Live::MelinaMirror as usize].0, "melina_mirror");
        assert_eq!(LIVE_NAMES[Live::RoundtableTrip as usize].0, "roundtable_trip");
        let mirror = LIVE_NAMES[Live::MelinaMirror as usize].1;
        assert!(mirror.contains("talk_sync.rs") && mirror.contains("melina_mirror.rs") && mirror.contains("solo_rules.rs"));
        let trip = LIVE_NAMES[Live::RoundtableTrip as usize].1;
        assert!(trip.contains("travel.rs") && trip.contains("flag_sync.rs"));
        assert!(!mirror.starts_with("log only") && !trip.starts_with("log only"));
        assert!(LIVE_ON[Live::MelinaMirror as usize].load(Ordering::Relaxed));
        assert!(LIVE_ON[Live::RoundtableTrip as usize].load(Ordering::Relaxed));
        assert!(live_melina_mirror() && live_roundtable_trip());
        assert_eq!(Live::RoundtableTrip as usize, 172);
    }

    /// docs/plans/2026-12-07c/08-world-mirror-npcs.md: `world_mirror` (behaviour) and `presence_diff` (probe) follow
    /// `roundtable_trip` (173-174, stamp `[defaults 2026-12-07o]`), both start on. Named when they ended the table in
    /// their own copy; the table's end and the exact stamp are pinned by the newest switch's test,
    /// `guest_team_as_host_ends_the_table`.
    #[test]
    fn world_mirror_and_presence_diff_end_the_table() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::WorldMirror as usize, Live::RoundtableTrip as usize + 1);
        assert_eq!(Live::PresenceDiff as usize, Live::WorldMirror as usize + 1);
        assert_eq!(LIVE_NAMES[Live::WorldMirror as usize].0, "world_mirror");
        assert_eq!(LIVE_NAMES[Live::PresenceDiff as usize].0, "presence_diff");
        let what = LIVE_NAMES[Live::WorldMirror as usize].1;
        assert!(what.contains("world_mirror.rs") && what.contains("flag_sync.rs") && !what.starts_with("probe"));
        let what = LIVE_NAMES[Live::PresenceDiff as usize].1;
        assert!(what.starts_with("probe:") && what.contains("draw_watch.rs"));
        assert!(LIVE_ON[Live::WorldMirror as usize].load(Ordering::Relaxed));
        assert!(LIVE_ON[Live::PresenceDiff as usize].load(Ordering::Relaxed));
        assert!(live_world_mirror() && live_presence_diff());
        assert_eq!(Live::PresenceDiff as usize, 174);
    }

    /// docs/plans/2026-12-07c/09-revived-copy-slides.md: `revive_watch` (a probe) right after `presence_diff` and
    /// `revive_full` right after it (175-176, stamp `[defaults 2026-12-07p]`), both on; `revive_full` is reserved (its
    /// research stopped the fix, PORT item 134) and gates nothing. Named when it ended the table in its own copy; the
    /// table's end and the exact stamp are pinned by the newest switch's test,
    /// `guest_team_as_host_ends_the_table`.
    #[test]
    fn revive_full_ends_the_table() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::ReviveWatch as usize, Live::PresenceDiff as usize + 1);
        assert_eq!(Live::ReviveFull as usize, Live::ReviveWatch as usize + 1);
        assert_eq!(LIVE_NAMES[Live::ReviveWatch as usize].0, "revive_watch");
        assert_eq!(LIVE_NAMES[Live::ReviveFull as usize].0, "revive_full");
        let watch = LIVE_NAMES[Live::ReviveWatch as usize].1;
        assert!(watch.starts_with("probe:") && watch.contains("revive_players.rs"));
        assert_eq!(LIVE_NAMES[Live::ReviveFull as usize].1, "reserved: not built in build 24 (see PORT item 134)");
        for which in [Live::ReviveWatch, Live::ReviveFull] {
            assert!(LIVE_ON[which as usize].load(Ordering::Relaxed));
        }
        assert!(live_revive_watch());
        assert_eq!(Live::ReviveFull as usize, 176);
    }

    /// docs/plans/2026-12-07c/10-gold-signs-for-the-guest.md: `guest_npc_signs` sits right after `revive_full` (177,
    /// stamp `[defaults 2026-12-07q]`), a behaviour switch that starts on. Named when it ended the table in its own
    /// copy; the table's end and the exact stamp are pinned by the newest switch's test,
    /// `guest_team_as_host_ends_the_table`.
    #[test]
    fn guest_npc_signs_ends_the_table() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::GuestNpcSigns as usize, Live::ReviveFull as usize + 1);
        assert_eq!(LIVE_NAMES[Live::GuestNpcSigns as usize].0, "guest_npc_signs");
        let what = LIVE_NAMES[Live::GuestNpcSigns as usize].1;
        assert!(what.contains("sign_watch.rs") && what.contains("gold summon signs"));
        assert!(!what.starts_with("log only"));
        assert!(LIVE_ON[Live::GuestNpcSigns as usize].load(Ordering::Relaxed));
        assert!(live_guest_npc_signs());
        assert_eq!(Live::GuestNpcSigns as usize, 177);
        // Off in a current switch file means the two new hooks are not placed at start; an older file or no line: on.
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nguest_npc_signs = off\n");
        assert_eq!(live_file_value(&file, "guest_npc_signs"), Some(false));
        assert_eq!(live_file_value("# [defaults 2026-12-07g]\nguest_npc_signs = off\n", "guest_npc_signs"), None);
    }

    /// docs/plans/2026-12-07c/11-logs-that-last-and-fewer-hitches.md: `log_budgets` and `os_query_budget` sit right
    /// after `guest_npc_signs` (178-179, stamp `[defaults 2026-12-07r]`), both behaviour switches that start on. Named
    /// when it ended the table in its own copy; the table's end and the exact stamp are pinned by the newest switch's
    /// test, `guest_team_as_host_ends_the_table`.
    #[test]
    fn os_query_budget_ends_the_table() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::LogBudgets as usize, Live::GuestNpcSigns as usize + 1);
        assert_eq!(Live::OsQueryBudget as usize, Live::LogBudgets as usize + 1);
        assert_eq!(LIVE_NAMES[Live::LogBudgets as usize].0, "log_budgets");
        assert_eq!(LIVE_NAMES[Live::OsQueryBudget as usize].0, "os_query_budget");
        let logs = LIVE_NAMES[Live::LogBudgets as usize].1;
        assert!(logs.contains("net_trace.rs") && logs.contains("session_probe.rs") && logs.contains("presence_probe.rs"));
        assert!(LIVE_NAMES[Live::OsQueryBudget as usize].1.contains("door_watch.rs"));
        assert!(LIVE_ON[Live::LogBudgets as usize].load(Ordering::Relaxed));
        assert!(LIVE_ON[Live::OsQueryBudget as usize].load(Ordering::Relaxed));
        assert!(live_log_budgets() && live_os_query_budget());
        assert_eq!(Live::OsQueryBudget as usize, 179);
    }

    /// Spec 2026-12-07/01: `combat_watch` sits right after `os_query_budget` (180, stamp `[defaults 2026-12-07s]`), a
    /// probe that starts on; the table's end and the exact stamp are pinned by the newest switch's test,
    /// `guest_team_as_host_ends_the_table`.
    #[test]
    fn combat_watch_sits_after_os_query_budget() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::CombatWatch as usize, Live::OsQueryBudget as usize + 1);
        assert_eq!(LIVE_NAMES[Live::CombatWatch as usize].0, "combat_watch");
        let what = LIVE_NAMES[Live::CombatWatch as usize].1;
        assert!(what.starts_with("log only") && what.contains("combat_watch.rs"));
        assert!(LIVE_ON[Live::CombatWatch as usize].load(Ordering::Relaxed));
        assert!(live_combat_watch());
        assert_eq!(Live::CombatWatch as usize, 180);
    }

    /// Same spec: the hit hooks' install follows the switch file read at install for `combat_watch` (as
    /// `sign_watch_off_at_start`): only an explicit `off` under the current stamp counts.
    #[test]
    fn combat_watch_off_at_start_reads_only_an_explicit_off() {
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\ncombat_watch = off\n");
        assert_eq!(live_file_value(&file, LIVE_NAMES[Live::CombatWatch as usize].0), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "combat_watch"), None);
    }

    /// docs/plans/2026-12-07/03-fast-enemy-sync.md: `fast_enemy_sync` and `smooth_enemy` sit right after `combat_watch`
    /// (181-182, stamp `[defaults 2026-12-07t]`), two behaviour switches that start on (the table's end and the stamp
    /// are pinned by `guest_team_as_host_ends_the_table`).
    #[test]
    fn fast_enemy_sync_and_smooth_enemy_sit_after_combat_watch() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::FastEnemySync as usize, Live::CombatWatch as usize + 1);
        assert_eq!(Live::SmoothEnemy as usize, Live::FastEnemySync as usize + 1);
        assert_eq!(LIVE_NAMES[Live::FastEnemySync as usize].0, "fast_enemy_sync");
        assert_eq!(LIVE_NAMES[Live::SmoothEnemy as usize].0, "smooth_enemy");
        assert!(LIVE_NAMES[Live::FastEnemySync as usize].1.contains("enemy_sync.rs"));
        assert!(LIVE_NAMES[Live::SmoothEnemy as usize].1.contains("partner_motion.rs"));
        for which in [Live::FastEnemySync, Live::SmoothEnemy] {
            assert!(!LIVE_NAMES[which as usize].1.starts_with("log only"));
            assert!(LIVE_ON[which as usize].load(Ordering::Relaxed));
        }
        assert!(live_fast_enemy_sync() && live_smooth_enemy());
        assert_eq!(Live::FastEnemySync as usize, 181);
        assert_eq!(Live::SmoothEnemy as usize, 182);
    }

    /// docs/plans/2026-12-07/04-parry-claims-dry-run.md: `parry_claim_watch` sits right after `smooth_enemy` (183), a
    /// probe that starts on; the table ends with it under the stamp `[defaults 2026-12-07u]` (spec 05 stopped at its
    /// research: no 184 `parry_claims`, no stamp v). The newest switch's test pins the table's end and the exact stamp:
    /// a later switch moves both pins to its own test, so a default changed without a new stamp fails here.
    #[test]
    fn parry_claim_watch_sits_after_smooth_enemy() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::ParryClaimWatch as usize, Live::SmoothEnemy as usize + 1);
        assert_eq!(LIVE_NAMES[Live::ParryClaimWatch as usize].0, "parry_claim_watch");
        let what = LIVE_NAMES[Live::ParryClaimWatch as usize].1;
        assert!(what.starts_with("log only") && what.contains("claim_watch.rs"));
        assert!(LIVE_ON[Live::ParryClaimWatch as usize].load(Ordering::Relaxed));
        assert!(live_parry_claim_watch());
        assert_eq!(Live::ParryClaimWatch as usize, 183);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nparry_claim_watch = off\n");
        assert_eq!(live_file_value(&file, "parry_claim_watch"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "parry_claim_watch"), None);
    }
    /// Crit co-op (owner 2026-12-08): `crit_every_enemy` sits right after `parry_claim_watch` (184), a behaviour that
    /// starts on (it ended the table under the stamp `[defaults 2026-12-07v]`; 2026-12-08: the pins of the table's end
    /// and the stamp moved to `guest_team_as_host_ends_the_table`).
    #[test]
    fn crit_every_enemy_sits_after_parry_claim_watch() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::CritEveryEnemy as usize, Live::ParryClaimWatch as usize + 1);
        assert_eq!(LIVE_NAMES[Live::CritEveryEnemy as usize].0, "crit_every_enemy");
        assert!(LIVE_NAMES[Live::CritEveryEnemy as usize].1.contains("features/crit_coop.rs"));
        assert!(LIVE_ON[Live::CritEveryEnemy as usize].load(Ordering::Relaxed));
        assert!(live_crit_every_enemy());
        assert_eq!(Live::CritEveryEnemy as usize, 184);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\ncrit_every_enemy = off\n");
        assert_eq!(live_file_value(&file, "crit_every_enemy"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "crit_every_enemy"), None);
    }

    /// docs/plans/2026-12-08/01 (PORT item 143): `death_gate_clear` (185) and `death_restart_driver` (186) sit right after
    /// `crit_every_enemy`, both behaviours that start on, added under the stamp `[defaults 2026-12-08a]`. The table's end
    /// and the exact stamp are pinned by the newest switch's test, `guest_team_as_host_ends_the_table`.
    #[test]
    fn death_switches_sit_after_crit_every_enemy() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::DeathGateClear as usize, Live::CritEveryEnemy as usize + 1);
        assert_eq!(Live::DeathRestartDriver as usize, Live::DeathGateClear as usize + 1);
        assert_eq!(LIVE_NAMES[Live::DeathGateClear as usize].0, "death_gate_clear");
        assert_eq!(LIVE_NAMES[Live::DeathRestartDriver as usize].0, "death_restart_driver");
        assert!(LIVE_NAMES[Live::DeathGateClear as usize].1.contains("PORT item 143"));
        assert!(LIVE_NAMES[Live::DeathRestartDriver as usize].1.contains("PORT item 143"));
        assert!(LIVE_ON[Live::DeathGateClear as usize].load(Ordering::Relaxed));
        assert!(LIVE_ON[Live::DeathRestartDriver as usize].load(Ordering::Relaxed));
        assert!(live_death_gate_clear());
        assert!(live_death_restart_driver());
        assert_eq!(Live::DeathRestartDriver as usize, 186);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\ndeath_gate_clear = off\ndeath_restart_driver = off\n");
        assert_eq!(live_file_value(&file, "death_gate_clear"), Some(false));
        assert_eq!(live_file_value(&file, "death_restart_driver"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "death_gate_clear"), None);
    }

    /// A guest always gets back in (spec 2026-12-08 02, PORT item 144): `boss_clear_joinable` (187) sits right after
    /// `death_restart_driver`, `kick_reopen` (188) right after it; both behaviours start on, added under the stamp
    /// `[defaults 2026-12-08b]`. The table's end and the exact stamp are pinned by `guest_team_as_host_ends_the_table`.
    #[test]
    fn boss_clear_joinable_and_kick_reopen_sit_after_death_restart_driver() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::BossClearJoinable as usize, Live::DeathRestartDriver as usize + 1);
        assert_eq!(Live::KickReopen as usize, Live::BossClearJoinable as usize + 1);
        assert_eq!(LIVE_NAMES[Live::BossClearJoinable as usize].0, "boss_clear_joinable");
        assert_eq!(LIVE_NAMES[Live::KickReopen as usize].0, "kick_reopen");
        assert!(LIVE_NAMES[Live::BossClearJoinable as usize].1.contains("boss_clear.rs"));
        assert!(LIVE_NAMES[Live::KickReopen as usize].1.contains("features/auto_session.rs"));
        assert!(LIVE_ON[Live::BossClearJoinable as usize].load(Ordering::Relaxed));
        assert!(LIVE_ON[Live::KickReopen as usize].load(Ordering::Relaxed));
        assert!(live_boss_clear_joinable() && live_kick_reopen());
        assert_eq!(Live::KickReopen as usize, 188);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nboss_clear_joinable = off\nkick_reopen = off\n");
        assert_eq!(live_file_value(&file, "boss_clear_joinable"), Some(false));
        assert_eq!(live_file_value(&file, "kick_reopen"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "kick_reopen"), None);
    }

    /// docs/plans/2026-12-08/03-partners-never-blink-after-a-ride.md: `copy_flip_watch` (189, a probe), `ride_end_resync`
    /// (190), `copy_flip_rebuild` (191, reserved: its research stopped the re-sync, PORT item 145) and
    /// `horse_copy_vanilla_sync` (192) sit right after `kick_reopen`, all on, added under the stamp `[defaults 2026-12-08c]`.
    /// The table's end and the exact stamp are pinned by `guest_team_as_host_ends_the_table`.
    #[test]
    fn phasing_switches_sit_after_kick_reopen() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::CopyFlipWatch as usize, Live::KickReopen as usize + 1);
        assert_eq!(Live::RideEndResync as usize, Live::CopyFlipWatch as usize + 1);
        assert_eq!(Live::CopyFlipRebuild as usize, Live::RideEndResync as usize + 1);
        assert_eq!(Live::HorseCopyVanillaSync as usize, Live::CopyFlipRebuild as usize + 1);
        let names = [
            (Live::CopyFlipWatch, "copy_flip_watch"),
            (Live::RideEndResync, "ride_end_resync"),
            (Live::CopyFlipRebuild, "copy_flip_rebuild"),
            (Live::HorseCopyVanillaSync, "horse_copy_vanilla_sync"),
        ];
        for (which, name) in names {
            assert_eq!(LIVE_NAMES[which as usize].0, name);
            assert!(LIVE_ON[which as usize].load(Ordering::Relaxed), "{name} starts on");
        }
        assert!(LIVE_NAMES[Live::CopyFlipWatch as usize].1.starts_with("log only"));
        assert!(LIVE_NAMES[Live::RideEndResync as usize].1.contains("horse_watch.rs"));
        assert_eq!(LIVE_NAMES[Live::CopyFlipRebuild as usize].1, "reserved: not built in build 27 (see PORT item 176)");
        assert!(LIVE_NAMES[Live::HorseCopyVanillaSync as usize].1.contains("enemy_sync.rs"));
        assert!(live_copy_flip_watch() && live_ride_end_resync() && live_horse_copy_vanilla_sync());
        assert_eq!(Live::HorseCopyVanillaSync as usize, 192);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nride_end_resync = off\n");
        assert_eq!(live_file_value(&file, "ride_end_resync"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "ride_end_resync"), None);
    }

    /// docs/plans/2026-12-08/04-boss-intro-by-the-walker.md: the four switches (193-196) sit after `horse_copy_vanilla_sync`,
    /// in order, every one on, added under the stamp `[defaults 2026-12-08d]`; `far_boss_on_guest` is
    /// reserved (PORT item 146). The table's end and the stamp are pinned by `guest_team_as_host_ends_the_table`.
    #[test]
    fn intro_switches_sit_after_horse_copy_vanilla_sync() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::IntroByWalker as usize, Live::HorseCopyVanillaSync as usize + 1);
        assert_eq!(Live::IntroFarNone as usize, Live::IntroByWalker as usize + 1);
        assert_eq!(Live::BossStartDistance as usize, Live::IntroFarNone as usize + 1);
        assert_eq!(Live::FarBossOnGuest as usize, Live::BossStartDistance as usize + 1);
        for (which, name) in [
            (Live::IntroByWalker, "intro_by_walker"),
            (Live::IntroFarNone, "intro_far_none"),
            (Live::BossStartDistance, "boss_start_distance"),
            (Live::FarBossOnGuest, "far_boss_on_guest"),
        ] {
            assert_eq!(LIVE_NAMES[which as usize].0, name);
            assert!(LIVE_ON[which as usize].load(Ordering::Relaxed), "{name}");
        }
        assert!(LIVE_NAMES[Live::IntroByWalker as usize].1.contains("boss_intro.rs"));
        // boss_start_distance was built in build 26 and retired in build 29 (spec 2026-12-28/04, PORT item 189);
        // far_boss_on_guest stays reserved.
        assert_eq!(LIVE_NAMES[Live::FarBossOnGuest as usize].1, "reserved: not built in build 25 (see PORT item 146)");
        assert_eq!(LIVE_NAMES[Live::BossStartDistance as usize].1, "retired in build 29: the host reads the guest's copy itself (party_place)");
        assert_eq!(Live::BossStartDistance as usize, 195);
        assert!(live_intro_by_walker() && live_intro_far_none());
        assert_eq!(Live::FarBossOnGuest as usize, 196);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nintro_far_none = off\n");
        assert_eq!(live_file_value(&file, "intro_far_none"), Some(false));
        assert_eq!(live_file_value(&file, "intro_by_walker"), None);
    }

    /// One parry verdict (docs/plans/2026-12-08/05-one-parry-verdict.md, PORT item 147): `parry_claims` (197) sits right
    /// after `far_boss_on_guest`, a behaviour that starts on, added under the stamp `[defaults 2026-12-08e]`. The table's
    /// end and the exact stamp are pinned by `guest_team_as_host_ends_the_table`. Its install reads only an explicit `off`
    /// under the current stamp.
    #[test]
    fn parry_claims_sits_after_far_boss_on_guest_and_starts_on() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::ParryClaims as usize, Live::FarBossOnGuest as usize + 1);
        assert_eq!(LIVE_NAMES[Live::ParryClaims as usize].0, "parry_claims");
        let what = LIVE_NAMES[Live::ParryClaims as usize].1;
        assert!(what.contains("parry_sole.rs") && what.contains("claim_watch.rs") && what.contains("off: build 24"));
        assert!(LIVE_ON[Live::ParryClaims as usize].load(Ordering::Relaxed));
        assert!(live_parry_claims());
        assert_eq!(Live::ParryClaims as usize, 197);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nparry_claims = off\n");
        assert_eq!(live_file_value(&file, "parry_claims"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "parry_claims"), None);
    }

    /// docs/plans/2026-12-08/06-spirit-ashes-in-co-op.md: `spirit_stones` (198) and `spirit_slots` (199) sit right after
    /// `parry_claims`, two behaviours that start on, added under the stamp `[defaults 2026-12-08f]`. The table's end and
    /// the exact stamp are pinned by `guest_team_as_host_ends_the_table`.
    #[test]
    fn spirit_stones_and_spirit_slots_sit_after_parry_claims() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::SpiritStones as usize, Live::ParryClaims as usize + 1);
        assert_eq!(Live::SpiritSlots as usize, Live::SpiritStones as usize + 1);
        assert_eq!(LIVE_NAMES[Live::SpiritStones as usize].0, "spirit_stones");
        assert_eq!(LIVE_NAMES[Live::SpiritSlots as usize].0, "spirit_slots");
        assert!(LIVE_NAMES[Live::SpiritStones as usize].1.contains("features/summons.rs"));
        assert!(LIVE_NAMES[Live::SpiritSlots as usize].1.contains("spirit_share.rs"));
        assert!(LIVE_ON[Live::SpiritStones as usize].load(Ordering::Relaxed));
        assert!(LIVE_ON[Live::SpiritSlots as usize].load(Ordering::Relaxed));
        assert!(live_spirit_stones() && live_spirit_slots());
        assert_eq!(Live::SpiritSlots as usize, 199);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nspirit_stones = off\nspirit_slots = off\n");
        assert_eq!(live_file_value(&file, "spirit_stones"), Some(false));
        assert_eq!(live_file_value(&file, "spirit_slots"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "spirit_slots"), None);
    }

    /// Spec 2026-12-08/08: `melina_spot` (200), `melina_rearm` (201) and `roundtable_arrival_wait` (202) sit right after
    /// `spirit_slots`, behaviours that start on, added under the stamp `[defaults 2026-12-08g]`. The table's end and the
    /// exact stamp are pinned by `guest_team_as_host_ends_the_table`.
    #[test]
    fn melina_spot_and_rearm_sit_after_spirit_slots() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::MelinaSpot as usize, Live::SpiritSlots as usize + 1);
        assert_eq!(Live::MelinaRearm as usize, Live::MelinaSpot as usize + 1);
        assert_eq!(LIVE_NAMES[Live::MelinaSpot as usize].0, "melina_spot");
        assert_eq!(LIVE_NAMES[Live::MelinaRearm as usize].0, "melina_rearm");
        for which in [Live::MelinaSpot, Live::MelinaRearm] {
            assert!(LIVE_NAMES[which as usize].1.contains("melina_mirror.rs"));
            assert!(LIVE_NAMES[which as usize].1.contains("build 24"));
            assert!(LIVE_ON[which as usize].load(Ordering::Relaxed));
        }
        assert!(live_melina_spot() && live_melina_rearm());
        assert_eq!(Live::RoundtableArrivalWait as usize, Live::MelinaRearm as usize + 1);
        assert_eq!(LIVE_NAMES[Live::RoundtableArrivalWait as usize].0, "roundtable_arrival_wait");
        assert!(LIVE_NAMES[Live::RoundtableArrivalWait as usize].1.contains("build 24"));
        assert!(LIVE_ON[Live::RoundtableArrivalWait as usize].load(Ordering::Relaxed) && live_roundtable_arrival_wait());
        assert_eq!(Live::RoundtableArrivalWait as usize, 202);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nmelina_spot = off\nmelina_rearm = off\n");
        assert_eq!(live_file_value(&file, "melina_spot"), Some(false));
        assert_eq!(live_file_value(&file, "melina_rearm"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "melina_spot"), None);
    }

    /// docs/plans/2026-12-08/09-the-games-own-banners.md: `grace_banner_near` (203) and `boss_banner_far` (204) follow
    /// `roundtable_arrival_wait`, behaviours that start on, added under the stamp `[defaults 2026-12-08h]`. The table's
    /// end and the exact stamp are pinned by `guest_team_as_host_ends_the_table`.
    #[test]
    fn banner_switches_sit_after_roundtable_arrival_wait() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::GraceBannerNear as usize, Live::RoundtableArrivalWait as usize + 1);
        assert_eq!(Live::BossBannerFar as usize, Live::GraceBannerNear as usize + 1);
        assert_eq!(LIVE_NAMES[Live::GraceBannerNear as usize].0, "grace_banner_near");
        assert_eq!(LIVE_NAMES[Live::BossBannerFar as usize].0, "boss_banner_far");
        assert!(LIVE_NAMES[Live::GraceBannerNear as usize].1.contains("game_banner.rs"));
        assert!(LIVE_NAMES[Live::BossBannerFar as usize].1.contains("game_banner.rs"));
        assert!(LIVE_ON[Live::GraceBannerNear as usize].load(Ordering::Relaxed));
        assert!(LIVE_ON[Live::BossBannerFar as usize].load(Ordering::Relaxed));
        assert!(live_grace_banner_near());
        assert!(live_boss_banner_far());
        assert_eq!(Live::BossBannerFar as usize, 204);
        for name in ["grace_banner_near", "boss_banner_far"] {
            let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n{name} = off\n");
            assert_eq!(live_file_value(&file, name), Some(false));
            assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), name), None);
        }
    }

    /// Spec 2026-12-08/10: `mirror_cheap_reads` (205) comes right after `boss_banner_far`, a behaviour that starts on,
    /// added under the stamp `[defaults 2026-12-08i]`. The table's end and the exact stamp are pinned by
    /// `guest_team_as_host_ends_the_table`.
    #[test]
    fn mirror_cheap_reads_sits_after_boss_banner_far() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::MirrorCheapReads as usize, Live::BossBannerFar as usize + 1);
        assert_eq!(LIVE_NAMES[Live::MirrorCheapReads as usize].0, "mirror_cheap_reads");
        assert!(LIVE_NAMES[Live::MirrorCheapReads as usize].1.contains("world_mirror.rs"));
        assert!(LIVE_ON[Live::MirrorCheapReads as usize].load(Ordering::Relaxed));
        assert!(live_mirror_cheap_reads());
        assert_eq!(Live::MirrorCheapReads as usize, 205);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nmirror_cheap_reads = off\n");
        assert_eq!(live_file_value(&file, "mirror_cheap_reads"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "mirror_cheap_reads"), None);
    }

    /// docs/plans/2026-12-08/11 (PORT item 153): `coop_write_saves` (206) sits right after `mirror_cheap_reads`, a
    /// behaviour that starts on, added under the stamp `[defaults 2026-12-08j]`. The table's end and the exact stamp are
    /// pinned by `guest_team_as_host_ends_the_table`.
    #[test]
    fn coop_write_saves_sits_after_mirror_cheap_reads() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::CoopWriteSaves as usize, Live::MirrorCheapReads as usize + 1);
        assert_eq!(LIVE_NAMES[Live::CoopWriteSaves as usize].0, "coop_write_saves");
        assert!(LIVE_NAMES[Live::CoopWriteSaves as usize].1.contains("flag_sync.rs"));
        assert!(LIVE_ON[Live::CoopWriteSaves as usize].load(Ordering::Relaxed));
        assert!(live_coop_write_saves());
        assert_eq!(Live::CoopWriteSaves as usize, 206);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\ncoop_write_saves = off\n");
        assert_eq!(live_file_value(&file, "coop_write_saves"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "coop_write_saves"), None);
    }

    /// Spec 2026-12-08/12 (PORT item 154): `pass_time_menu_only` (207) sits right after `coop_write_saves`, a behaviour
    /// that starts on, added under the stamp `[defaults 2026-12-08k]`. The table's end and the exact stamp are pinned by
    /// `guest_team_as_host_ends_the_table`.
    #[test]
    fn pass_time_menu_only_sits_after_coop_write_saves() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::PassTimeMenuOnly as usize, Live::CoopWriteSaves as usize + 1);
        assert_eq!(LIVE_NAMES[Live::PassTimeMenuOnly as usize].0, "pass_time_menu_only");
        assert!(LIVE_NAMES[Live::PassTimeMenuOnly as usize].1.contains("solo_feel.rs"));
        assert!(LIVE_ON[Live::PassTimeMenuOnly as usize].load(Ordering::Relaxed));
        assert!(live_pass_time_menu_only());
        assert_eq!(Live::PassTimeMenuOnly as usize, 207);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\npass_time_menu_only = off\n");
        assert_eq!(live_file_value(&file, "pass_time_menu_only"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "pass_time_menu_only"), None);
    }

    /// docs/plans/2026-12-08/13 (PORT item 155): `held_death_place` (208) sits right after `pass_time_menu_only`, a
    /// behaviour that starts on; `grace_list_repair` now starts off. The table's end and the exact stamp are pinned by the
    /// newest switch's test, `guest_team_as_host_ends_the_table`.
    #[test]
    fn held_death_place_sits_after_pass_time_menu_only() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::HeldDeathPlace as usize, Live::PassTimeMenuOnly as usize + 1);
        assert_eq!(LIVE_NAMES[Live::HeldDeathPlace as usize].0, "held_death_place");
        assert!(LIVE_NAMES[Live::HeldDeathPlace as usize].1.contains("respawn_target.rs"));
        assert!(LIVE_ON[Live::HeldDeathPlace as usize].load(Ordering::Relaxed));
        assert!(live_held_death_place());
        assert_eq!(Live::HeldDeathPlace as usize, 208);
        // grace_list_repair (87) ships off: its "missing" line stays, no write.
        assert_eq!(Live::GraceListRepair as usize, 87);
        assert_eq!(LIVE_NAMES[Live::GraceListRepair as usize].0, "grace_list_repair");
        assert!(!LIVE_ON[Live::GraceListRepair as usize].load(Ordering::Relaxed));
        assert!(LIVE_NAMES[Live::GraceListRepair as usize].1.contains("OFF"));
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nheld_death_place = off\n");
        assert_eq!(live_file_value(&file, "held_death_place"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "held_death_place"), None);
    }

    /// docs/plans/2026-12-09/01 (PORT item 158): `guest_rest_story` (209) sits right after `held_death_place`, on, added
    /// under the stamp `[defaults 2026-12-09a]`, reserved in build 26; docs/plans/2026-12-09b/11 (PORT item 180) built it
    /// with the same index, name and default (no stamp). The table's end and the exact stamp are pinned by the newest
    /// switch's test, `guest_team_as_host_ends_the_table` (this test was the end pin `guest_rest_story_ends_the_table`,
    /// then `guest_rest_story_sits_after_held_death_place`).
    #[test]
    fn guest_rest_story_is_built() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::GuestRestStory as usize, Live::HeldDeathPlace as usize + 1);
        assert_eq!(LIVE_NAMES[Live::GuestRestStory as usize].0, "guest_rest_story");
        assert!(!LIVE_NAMES[Live::GuestRestStory as usize].1.starts_with("reserved"));
        assert!(LIVE_NAMES[Live::GuestRestStory as usize].1.contains("off: build 26"));
        assert!(LIVE_ON[Live::GuestRestStory as usize].load(Ordering::Relaxed));
        assert_eq!(Live::GuestRestStory as usize, 209);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nguest_rest_story = off\nboss_start_distance = off\n");
        assert_eq!(live_file_value(&file, "guest_rest_story"), Some(false));
        assert_eq!(live_file_value(&file, "boss_start_distance"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "guest_rest_story"), None);
    }

    /// docs/plans/2026-12-09/03 (PORT item 160): `spirit_create_any_block` (210) sits right after `guest_rest_story`, on,
    /// added under the stamp `[defaults 2026-12-09b]`, reserved in build 26; docs/plans/2026-12-09b/12 (PORT item 181)
    /// built it with the same index, name and default (no stamp). The table's end and the exact stamp are pinned by
    /// `guest_team_as_host_ends_the_table` (this test was `spirit_create_any_block_sits_after_guest_rest_story`).
    #[test]
    fn spirit_create_any_block_is_built() {
        assert_eq!(Live::SpiritCreateAnyBlock as usize, Live::GuestRestStory as usize + 1);
        assert_eq!(Live::SpiritCreateAnyBlock as usize, 210);
        assert_eq!(LIVE_NAMES[Live::SpiritCreateAnyBlock as usize].0, "spirit_create_any_block");
        assert!(!LIVE_NAMES[Live::SpiritCreateAnyBlock as usize].1.starts_with("reserved"));
        assert!(LIVE_NAMES[Live::SpiritCreateAnyBlock as usize].1.contains("off: build 26"));
        assert!(LIVE_ON[Live::SpiritCreateAnyBlock as usize].load(Ordering::Relaxed));
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nspirit_create_any_block = off\n");
        assert_eq!(live_file_value(&file, "spirit_create_any_block"), Some(false));
    }

    /// docs/plans/2026-12-09/04 (PORT item 161): `force_parry_sole` (211) sits right after `spirit_create_any_block`, on,
    /// added under the stamp `[defaults 2026-12-09c]`. The table's end and the exact stamp are pinned by
    /// `guest_team_as_host_ends_the_table`.
    #[test]
    fn force_parry_sole_sits_after_spirit_create_any_block() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::ForceParrySole as usize, Live::SpiritCreateAnyBlock as usize + 1);
        assert_eq!(LIVE_NAMES[Live::ForceParrySole as usize].0, "force_parry_sole");
        assert!(LIVE_NAMES[Live::ForceParrySole as usize].1.contains("force-parry block"));
        assert!(LIVE_ON[Live::ForceParrySole as usize].load(Ordering::Relaxed));
        assert!(live_force_parry_sole());
        assert_eq!(Live::ForceParrySole as usize, 211);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nforce_parry_sole = off\n");
        assert_eq!(live_file_value(&file, "force_parry_sole"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "force_parry_sole"), None);
    }

    /// docs/plans/2026-12-09/05 (PORT item 162): `crit_thrown_hits` (212) and `crit_stance_kept` (213) sit right after
    /// `force_parry_sole`, on, added under the stamp `[defaults 2026-12-09d]`. The table's end and the exact stamp are
    /// pinned by `guest_team_as_host_ends_the_table`.
    #[test]
    fn crit_switches_sit_after_force_parry_sole() {
        assert_eq!(Live::CritThrownHits as usize, Live::ForceParrySole as usize + 1);
        assert_eq!(Live::CritStanceKept as usize, Live::CritThrownHits as usize + 1);
        assert_eq!(Live::CritThrownHits as usize, 212);
        assert_eq!(Live::CritStanceKept as usize, 213);
        assert_eq!(LIVE_NAMES[Live::CritThrownHits as usize].0, "crit_thrown_hits");
        assert_eq!(LIVE_NAMES[Live::CritStanceKept as usize].0, "crit_stance_kept");
        assert!(LIVE_NAMES[Live::CritThrownHits as usize].1.contains("crit_coop.rs"));
        assert!(LIVE_NAMES[Live::CritStanceKept as usize].1.contains("no stance"));
        assert!(LIVE_ON[Live::CritThrownHits as usize].load(Ordering::Relaxed) && LIVE_ON[Live::CritStanceKept as usize].load(Ordering::Relaxed));
        assert!(live_crit_thrown_hits() && live_crit_stance_kept());
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\ncrit_thrown_hits = off\ncrit_stance_kept = off\n");
        assert_eq!(live_file_value(&file, "crit_thrown_hits"), Some(false));
        assert_eq!(live_file_value(&file, "crit_stance_kept"), Some(false));
    }

    /// docs/plans/2026-12-09/06 (PORT item 163): `scripted_loss_host_dies` (214) sits right after `crit_stance_kept`, on,
    /// added under the stamp `[defaults 2026-12-09e]` (the table's end and the exact stamp are pinned by the newest
    /// switch's test, `guest_team_as_host_ends_the_table`).
    #[test]
    fn scripted_loss_host_dies_sits_after_crit_stance_kept() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::ScriptedLossHostDies as usize, Live::CritStanceKept as usize + 1);
        assert_eq!(LIVE_NAMES[Live::ScriptedLossHostDies as usize].0, "scripted_loss_host_dies");
        assert!(LIVE_NAMES[Live::ScriptedLossHostDies as usize].1.contains("2004[12]"));
        assert!(LIVE_NAMES[Live::ScriptedLossHostDies as usize].1.contains("decided by the party"));
        assert!(LIVE_ON[Live::ScriptedLossHostDies as usize].load(Ordering::Relaxed));
        assert!(live_scripted_loss_host_dies());
        assert_eq!(Live::ScriptedLossHostDies as usize, 214);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nscripted_loss_host_dies = off\n");
        assert_eq!(live_file_value(&file, "scripted_loss_host_dies"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "scripted_loss_host_dies"), None);
    }

    /// docs/plans/2026-12-09/07 (PORT item 164): `npc_sign_anywhere` (215) sits right after `scripted_loss_host_dies`, on,
    /// added under the stamp `[defaults 2026-12-09f]` (the table's end and the exact stamp are pinned by the newest
    /// switch's test, `guest_team_as_host_ends_the_table`).
    #[test]
    fn npc_sign_anywhere_sits_after_scripted_loss_host_dies() {
        assert_eq!(Live::NpcSignAnywhere as usize, Live::ScriptedLossHostDies as usize + 1);
        assert_eq!(Live::NpcSignAnywhere as usize, 215);
        assert_eq!(LIVE_NAMES[Live::NpcSignAnywhere as usize].0, "npc_sign_anywhere");
        assert!(LIVE_ON[Live::NpcSignAnywhere as usize].load(Ordering::Relaxed));
        assert!(live_npc_sign_anywhere());
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nnpc_sign_anywhere = off\n");
        assert_eq!(live_file_value(&file, "npc_sign_anywhere"), Some(false));
    }

    /// docs/plans/2026-12-09/08 (PORT item 165): `partner_touch_request` (216) and `grace_unloaded_unusable` (217) sit
    /// right after `npc_sign_anywhere`, on, added under the stamp `[defaults 2026-12-09g]` (the table's end and the exact
    /// stamp are pinned by the newest switch's test, `guest_team_as_host_ends_the_table`; this test was the end pin
    /// `grace_unloaded_unusable_ends_the_table`).
    #[test]
    fn grace_unloaded_unusable_sits_after_npc_sign_anywhere() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::PartnerTouchRequest as usize, Live::NpcSignAnywhere as usize + 1);
        assert_eq!(Live::GraceUnloadedUnusable as usize, Live::PartnerTouchRequest as usize + 1);
        assert_eq!(LIVE_NAMES[Live::PartnerTouchRequest as usize].0, "partner_touch_request");
        assert_eq!(LIVE_NAMES[Live::GraceUnloadedUnusable as usize].0, "grace_unloaded_unusable");
        assert!(LIVE_ON[Live::PartnerTouchRequest as usize].load(Ordering::Relaxed));
        assert!(LIVE_ON[Live::GraceUnloadedUnusable as usize].load(Ordering::Relaxed));
        assert!(live_partner_touch_request() && live_grace_unloaded_unusable());
        assert_eq!(Live::GraceUnloadedUnusable as usize, 217);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\npartner_touch_request = off\ngrace_unloaded_unusable = off\n");
        assert_eq!(live_file_value(&file, "partner_touch_request"), Some(false));
        assert_eq!(live_file_value(&file, "grace_unloaded_unusable"), Some(false));
    }

    /// docs/plans/2026-12-09/09 (PORT item 166): `talk_key_owner` (218) and `talk_on_mirror` (219) sit right after
    /// `grace_unloaded_unusable`, on, added under the stamp `[defaults 2026-12-09h]` (the table's end and the exact stamp
    /// are pinned by the newest switch's test, `guest_team_as_host_ends_the_table`).
    #[test]
    fn talk_switches_sit_after_grace_unloaded_unusable() {
        assert_eq!(Live::TalkKeyOwner as usize, Live::GraceUnloadedUnusable as usize + 1);
        assert_eq!(Live::TalkOnMirror as usize, Live::TalkKeyOwner as usize + 1);
        assert_eq!(Live::TalkKeyOwner as usize, 218);
        assert_eq!(Live::TalkOnMirror as usize, 219);
        assert_eq!(LIVE_NAMES[Live::TalkKeyOwner as usize].0, "talk_key_owner");
        assert_eq!(LIVE_NAMES[Live::TalkOnMirror as usize].0, "talk_on_mirror");
        assert!(LIVE_ON[Live::TalkKeyOwner as usize].load(Ordering::Relaxed) && LIVE_ON[Live::TalkOnMirror as usize].load(Ordering::Relaxed));
        assert!(live_talk_key_owner() && live_talk_on_mirror());
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\ntalk_key_owner = off\ntalk_on_mirror = off\n");
        assert_eq!(live_file_value(&file, "talk_key_owner"), Some(false));
        assert_eq!(live_file_value(&file, "talk_on_mirror"), Some(false));
    }

    /// docs/plans/2026-12-09/10 (PORT item 167): `melina_rearm_in_range` (220) and `melina_anim_mirror` (221, reserved in
    /// build 26: its research stopped decision 2) sit right after `talk_on_mirror`, on, added under the stamp `[defaults
    /// 2026-12-09i]`; docs/plans/2026-12-09b/13 (PORT item 182) built 221 with the same index, name and default (no
    /// stamp). The table's end and the exact stamp are pinned by the newest switch's test,
    /// `guest_team_as_host_ends_the_table` (this test was the end pin `melina_anim_mirror_ends_the_table`, then
    /// `melina_anim_mirror_sits_after_talk_on_mirror`).
    #[test]
    fn melina_anim_mirror_is_built() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::MelinaRearmInRange as usize, Live::TalkOnMirror as usize + 1);
        assert_eq!(Live::MelinaAnimMirror as usize, Live::MelinaRearmInRange as usize + 1);
        assert_eq!(LIVE_NAMES[Live::MelinaRearmInRange as usize].0, "melina_rearm_in_range");
        assert_eq!(LIVE_NAMES[Live::MelinaAnimMirror as usize].0, "melina_anim_mirror");
        assert!(!LIVE_NAMES[Live::MelinaAnimMirror as usize].1.starts_with("reserved"));
        assert!(LIVE_NAMES[Live::MelinaAnimMirror as usize].1.contains("off: build 26"));
        assert!(live_melina_anim_mirror());
        assert!(LIVE_ON[Live::MelinaRearmInRange as usize].load(Ordering::Relaxed));
        assert!(LIVE_ON[Live::MelinaAnimMirror as usize].load(Ordering::Relaxed));
        assert!(live_melina_rearm_in_range());
        assert_eq!(Live::MelinaAnimMirror as usize, 221);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nmelina_rearm_in_range = off\nmelina_anim_mirror = off\n");
        assert_eq!(live_file_value(&file, "melina_rearm_in_range"), Some(false));
        assert_eq!(live_file_value(&file, "melina_anim_mirror"), Some(false));
    }

    /// docs/plans/2026-12-09/11 (PORT item 168): `dismount_waits` (222), `mount_after_horse` (223) and `rider_no_snap`
    /// (224) sit right after `melina_anim_mirror`, on, added under the stamp `[defaults 2026-12-09j]` (the table's end and
    /// the exact stamp are pinned by the newest switch's test, `guest_team_as_host_ends_the_table`).
    #[test]
    fn riding_switches_sit_after_melina_anim_mirror() {
        assert_eq!(Live::DismountWaits as usize, Live::MelinaAnimMirror as usize + 1);
        assert_eq!(Live::MountAfterHorse as usize, Live::DismountWaits as usize + 1);
        assert_eq!(Live::RiderNoSnap as usize, Live::MountAfterHorse as usize + 1);
        assert_eq!((Live::DismountWaits as usize, Live::MountAfterHorse as usize, Live::RiderNoSnap as usize), (222, 223, 224));
        assert_eq!(LIVE_NAMES[Live::DismountWaits as usize].0, "dismount_waits");
        assert_eq!(LIVE_NAMES[Live::MountAfterHorse as usize].0, "mount_after_horse");
        assert_eq!(LIVE_NAMES[Live::RiderNoSnap as usize].0, "rider_no_snap");
        for s in [Live::DismountWaits, Live::MountAfterHorse, Live::RiderNoSnap] {
            assert!(LIVE_ON[s as usize].load(Ordering::Relaxed));
            assert!(!LIVE_NAMES[s as usize].1.starts_with("reserved"));
        }
        // mount_after_horse was built in build 26 and retired in build 29 (spec 2026-12-28/09, PORT item 194).
        assert!(LIVE_NAMES[223].1.starts_with("retired in build 29") && LIVE_NAMES[223].1.contains("mount_real_branch"));
        assert!(live_dismount_waits() && live_rider_no_snap());
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\ndismount_waits = off\nrider_no_snap = off\n");
        assert_eq!(live_file_value(&file, "dismount_waits"), Some(false));
        assert_eq!(live_file_value(&file, "rider_no_snap"), Some(false));
    }

    /// docs/plans/2026-12-09/12 (PORT item 169): `spectate_ammo` (225) and `spectate_swap_highlight` (226, reserved in
    /// build 26, built in build 27: PORT item 184) sit right after `rider_no_snap`, on, added under the stamp `[defaults 2026-12-09k]`
    /// (the table's end and the exact stamp are pinned by the newest switch's test, `guest_team_as_host_ends_the_table`).
    #[test]
    fn spectate_swap_highlight_sits_after_spectate_ammo() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::SpectateAmmo as usize, Live::RiderNoSnap as usize + 1);
        assert_eq!(Live::SpectateSwapHighlight as usize, Live::SpectateAmmo as usize + 1);
        assert_eq!(LIVE_NAMES[Live::SpectateAmmo as usize].0, "spectate_ammo");
        assert_eq!(LIVE_NAMES[Live::SpectateSwapHighlight as usize].0, "spectate_swap_highlight");
        assert!(LIVE_NAMES[Live::SpectateSwapHighlight as usize].1.contains("off: build 26"));
        assert!(LIVE_ON[Live::SpectateAmmo as usize].load(Ordering::Relaxed));
        assert!(LIVE_ON[Live::SpectateSwapHighlight as usize].load(Ordering::Relaxed));
        assert!(live_spectate_ammo());
        assert_eq!(Live::SpectateSwapHighlight as usize, 226);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nspectate_ammo = off\nspectate_swap_highlight = off\n");
        assert_eq!(live_file_value(&file, "spectate_ammo"), Some(false));
        assert_eq!(live_file_value(&file, "spectate_swap_highlight"), Some(false));
    }

    /// docs/plans/2026-12-09b/01 (PORT item 170): `title_leave` (227) sits right after `spectate_swap_highlight`, on,
    /// added under the stamp `[defaults 2026-12-09l]` (the table's end and the exact stamp are pinned by the newest
    /// switch's test, `guest_team_as_host_ends_the_table`).
    #[test]
    fn title_leave_sits_after_spectate_swap_highlight() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::TitleLeave as usize, Live::SpectateSwapHighlight as usize + 1);
        assert_eq!(LIVE_NAMES[Live::TitleLeave as usize].0, "title_leave");
        assert!(!LIVE_NAMES[Live::TitleLeave as usize].1.starts_with("reserved"));
        assert!(LIVE_ON[Live::TitleLeave as usize].load(Ordering::Relaxed));
        assert!(live(Live::TitleLeave));
        assert_eq!(Live::TitleLeave as usize, 227);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\ntitle_leave = off\n");
        assert_eq!(live_file_value(&file, "title_leave"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "title_leave"), None);
    }

    /// docs/plans/2026-12-09b/05 (PORT item 174): `parry_two_requests` (228) sits right after `title_leave`, on, added
    /// under the stamp `[defaults 2026-12-09m]` (the table's end and the exact stamp are pinned by the newest switch's
    /// test, `guest_team_as_host_ends_the_table`).
    #[test]
    fn parry_two_requests_sits_after_title_leave() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::ParryTwoRequests as usize, Live::TitleLeave as usize + 1);
        assert_eq!(LIVE_NAMES[Live::ParryTwoRequests as usize].0, "parry_two_requests");
        assert!(!LIVE_NAMES[Live::ParryTwoRequests as usize].1.starts_with("reserved"));
        assert!(LIVE_ON[Live::ParryTwoRequests as usize].load(Ordering::Relaxed));
        assert!(live_parry_two_requests());
        assert_eq!(Live::ParryTwoRequests as usize, 228);
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nparry_two_requests = off\n");
        assert_eq!(live_file_value(&file, "parry_two_requests"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "parry_two_requests"), None);
    }

    /// docs/plans/2026-12-09b/06 (PORT item 175): `cutscene_start_stall` (229), `trip_home_watch` (230) and
    /// `scene_busy_pause` (231) sit right after `parry_two_requests`, on, added under the stamp `[defaults 2026-12-09n]`
    /// (the table's end and the exact stamp are pinned by the newest switch's test, `guest_team_as_host_ends_the_table`;
    /// this test was the end pin `scene_busy_pause_ends_the_table`).
    #[test]
    fn scene_busy_pause_sits_after_parry_two_requests() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        let added = [
            (Live::CutsceneStartStall, "cutscene_start_stall", 229, live_cutscene_start_stall as fn() -> bool),
            (Live::TripHomeWatch, "trip_home_watch", 230, live_trip_home_watch),
            (Live::SceneBusyPause, "scene_busy_pause", 231, live_scene_busy_pause),
        ];
        assert_eq!(Live::CutsceneStartStall as usize, Live::ParryTwoRequests as usize + 1);
        for (sw, name, index, on) in added {
            assert_eq!(sw as usize, index);
            assert_eq!(LIVE_NAMES[index].0, name);
            assert!(!LIVE_NAMES[index].1.starts_with("reserved"));
            assert!(LIVE_ON[index].load(Ordering::Relaxed));
            assert!(on());
            let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n{name} = off\n");
            assert_eq!(live_file_value(&file, name), Some(false));
            assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), name), None);
        }
    }

    /// docs/plans/2026-12-09b/07 (PORT item 176): `horse_origin_fix` (232) and `whistle_after_share` (233) sit right
    /// after `scene_busy_pause`, on, added under the stamp `[defaults 2026-12-09o]`; `copy_flip_rebuild` (191) stays
    /// reserved (R4 found no writer of the second spot). The table's end and the exact stamp are pinned by the newest
    /// switch's test, `guest_team_as_host_ends_the_table`.
    #[test]
    fn whistle_after_share_sits_after_scene_busy_pause() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        // horse_origin_fix was built in build 27 and retired in build 29 (spec 2026-12-28/10, PORT item 195).
        assert_eq!((Live::HorseOriginFix as usize, LIVE_NAMES[232].0), (232, "horse_origin_fix"));
        assert!(LIVE_NAMES[232].1.starts_with("retired in build 29") && LIVE_NAMES[232].1.contains("horse_anchor"));
        let added = [(Live::WhistleAfterShare, "whistle_after_share", 233, live_whistle_after_share as fn() -> bool)];
        assert_eq!(Live::HorseOriginFix as usize, Live::SceneBusyPause as usize + 1);
        for (sw, name, index, on) in added {
            assert_eq!(sw as usize, index);
            assert_eq!(LIVE_NAMES[index].0, name);
            assert!(!LIVE_NAMES[index].1.starts_with("reserved"));
            assert!(LIVE_ON[index].load(Ordering::Relaxed));
            assert!(on());
            let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n{name} = off\n");
            assert_eq!(live_file_value(&file, name), Some(false));
            assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), name), None);
        }
        assert_eq!(Live::CopyFlipRebuild as usize, 191);
        assert!(LIVE_NAMES[191].1.starts_with("reserved: not built in build 27"));
    }

    /// docs/plans/2026-12-09b/08 (PORT item 177): `crit_hit_no_release` (234) sits right after `whistle_after_share`,
    /// on, added under the stamp `[defaults 2026-12-09p]`. The table's end and the exact stamp are pinned by
    /// `guest_team_as_host_ends_the_table` (this test was the end pin `crit_hit_no_release_ends_the_table`).
    #[test]
    fn crit_hit_no_release_sits_after_whistle_after_share() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::CritHitNoRelease as usize, Live::WhistleAfterShare as usize + 1);
        assert_eq!(Live::CritHitNoRelease as usize, 234);
        assert_eq!(LIVE_NAMES[234].0, "crit_hit_no_release");
        assert!(!LIVE_NAMES[234].1.starts_with("reserved"));
        assert!(LIVE_ON[234].load(Ordering::Relaxed));
        assert!(live_crit_hit_no_release());
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\ncrit_hit_no_release = off\n");
        assert_eq!(live_file_value(&file, "crit_hit_no_release"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "crit_hit_no_release"), None);
    }

    /// docs/plans/2026-12-09b/14 (PORT item 183): `melina_face_here` (235) sits right after `crit_hit_no_release`, on,
    /// added under the stamp `[defaults 2026-12-09q]`. The table's end and the exact stamp are pinned by
    /// `guest_team_as_host_ends_the_table` (this test was the end pin `melina_face_here_ends_the_table`).
    #[test]
    fn melina_face_here_sits_after_crit_hit_no_release() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::MelinaFaceHere as usize, Live::CritHitNoRelease as usize + 1);
        assert_eq!(Live::MelinaFaceHere as usize, 235);
        assert_eq!(LIVE_NAMES[235].0, "melina_face_here");
        assert!(!LIVE_NAMES[235].1.starts_with("reserved"));
        assert!(LIVE_NAMES[235].1.contains("off: build 26"));
        assert!(LIVE_ON[235].load(Ordering::Relaxed));
        assert!(live_melina_face_here());
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nmelina_face_here = off\n");
        assert_eq!(live_file_value(&file, "melina_face_here"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "melina_face_here"), None);
    }

    /// docs/plans/2026-12-09b/15 (PORT item 184): `spectate_swap_highlight` (226) is built: same index, name and
    /// default (on), no stamp of its own; its text names its off meaning.
    #[test]
    fn spectate_swap_highlight_is_built() {
        assert_eq!(Live::SpectateSwapHighlight as usize, 226);
        assert_eq!(LIVE_NAMES[226].0, "spectate_swap_highlight");
        assert!(!LIVE_NAMES[226].1.starts_with("reserved"));
        assert!(LIVE_NAMES[226].1.contains("off: build 26"));
        assert!(LIVE_ON[226].load(Ordering::Relaxed));
        assert!(live_spectate_swap_highlight());
    }

    /// docs/plans/2026-12-09b/16 (PORT item 185): `spectate_pouch` (236) sits right after `melina_face_here`, on, added
    /// under the stamp `[defaults 2026-12-09r]` (the spec's `spectate_pouch_is_on`). The table's end and the exact stamp
    /// are pinned by `guest_team_as_host_ends_the_table` (this test was the end pin `spectate_pouch_ends_the_table`).
    #[test]
    fn spectate_pouch_sits_after_melina_face_here() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::SpectatePouch as usize, Live::MelinaFaceHere as usize + 1);
        assert_eq!(Live::SpectatePouch as usize, 236);
        assert_eq!(LIVE_NAMES[236].0, "spectate_pouch");
        assert!(!LIVE_NAMES[236].1.starts_with("reserved"));
        assert!(LIVE_NAMES[236].1.contains("off: build 26"));
        assert!(LIVE_ON[236].load(Ordering::Relaxed));
        assert!(live_spectate_pouch());
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nspectate_pouch = off\n");
        assert_eq!(live_file_value(&file, "spectate_pouch"), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "spectate_pouch"), None);
    }

    /// docs/plans/2026-12-28/01 (PORT item 186): `send_budget` (237), `reset_fast_tick` (238) and `recv_pool_large` (239)
    /// sit right after `spectate_pouch`, on, added under the stamp `[defaults 2026-12-28a]`. The table's end and the exact
    /// stamp are pinned by `guest_team_as_host_ends_the_table` (this test was the end pin
    /// `recv_pool_large_ends_the_table`).
    #[test]
    fn the_send_budget_switches_sit_after_spectate_pouch() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::SendBudget as usize, Live::SpectatePouch as usize + 1);
        for (which, at, name, off) in [
            (Live::SendBudget, 237, "send_budget", "off: the game's 256"),
            (Live::ResetFastTick, 238, "reset_fast_tick", "off: build 27"),
            (Live::RecvPoolLarge, 239, "recv_pool_large", "off: the game's 2048"),
        ] {
            assert_eq!(which as usize, at);
            assert_eq!(LIVE_NAMES[at].0, name);
            assert!(!LIVE_NAMES[at].1.starts_with("reserved"), "{name}");
            assert!(LIVE_NAMES[at].1.contains(off), "{name}");
            assert!(LIVE_ON[at].load(Ordering::Relaxed), "{name}");
            let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n{name} = off\n");
            assert_eq!(live_file_value(&file, name), Some(false));
            assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), name), None);
        }
        assert!(live_send_budget() && live_reset_fast_tick() && live_recv_pool_large());
    }

    /// docs/plans/2026-12-28/02 (PORT item 187): `kept_guest_prompts` (240) and `role_reward_veto` (241) sit right after
    /// `recv_pool_large`, on, added under the stamp `[defaults 2026-12-28b]`; docs/plans/2026-12-28/03 (PORT item 188):
    /// `temp_flags_follow_map` (242) right after them, on, under `[defaults 2026-12-28c]`. The table's end and the exact stamp
    /// are pinned by `guest_team_as_host_ends_the_table` (this test was the end pin `temp_flags_follow_map_ends_the_table`).
    #[test]
    fn the_leave_lock_and_temp_flag_switches_sit_after_recv_pool_large() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::KeptGuestPrompts as usize, Live::RecvPoolLarge as usize + 1);
        for (which, at, name) in [
            (Live::KeptGuestPrompts, 240, "kept_guest_prompts"),
            (Live::RoleRewardVeto, 241, "role_reward_veto"),
            (Live::TempFlagsFollowMap, 242, "temp_flags_follow_map"),
        ] {
            assert_eq!(which as usize, at);
            assert_eq!(LIVE_NAMES[at].0, name);
            assert!(!LIVE_NAMES[at].1.starts_with("reserved"), "{name}");
            assert!(LIVE_NAMES[at].1.contains("off: build 27"), "{name}");
            assert!(LIVE_ON[at].load(Ordering::Relaxed), "{name}");
            let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n{name} = off\n");
            assert_eq!(live_file_value(&file, name), Some(false));
            assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), name), None);
        }
        assert!(live_kept_guest_prompts() && live_role_reward_veto() && live_temp_flags_follow_map());
    }

    /// docs/plans/2026-12-28/04 (PORT item 189): `party_place` (243), `guest_own_type` (244) and `networked_flags_now` (245)
    /// sit right after `temp_flags_follow_map`, on, added under the stamp `[defaults 2026-12-28d]`. The table's end and the
    /// exact stamp are pinned by `guest_team_as_host_ends_the_table` (this test was the end pin
    /// `networked_flags_now_ends_the_table`).
    #[test]
    fn the_party_place_switches_sit_after_temp_flags_follow_map() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::PartyPlace as usize, Live::TempFlagsFollowMap as usize + 1);
        for (which, at, name, off) in [
            (Live::PartyPlace, 243, "party_place", "off: only recognised boss starts"),
            (Live::GuestOwnType, 244, "guest_own_type", "off: build 27"),
            (Live::NetworkedFlagsNow, 245, "networked_flags_now", "off: build 27"),
        ] {
            assert_eq!(which as usize, at);
            assert_eq!(LIVE_NAMES[at].0, name);
            assert!(!LIVE_NAMES[at].1.starts_with("reserved") && LIVE_NAMES[at].1.contains(off), "{name}");
            assert!(LIVE_ON[at].load(Ordering::Relaxed), "{name}");
            let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n{name} = off\n");
            assert_eq!(live_file_value(&file, name), Some(false));
        }
        assert!(live_party_place() && live_networked_flags_now());
    }

    /// docs/plans/2026-12-28/05 (PORT item 190): `held_host_alive` (246) sits right after `networked_flags_now`, on, added
    /// under the stamp `[defaults 2026-12-28e]`. The table's end and the exact stamp are pinned by
    /// `guest_team_as_host_ends_the_table` (this test was the end pin `held_host_alive_ends_the_table`).
    #[test]
    fn held_host_alive_sits_after_networked_flags_now() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::HeldHostAlive as usize, Live::NetworkedFlagsNow as usize + 1);
        assert_eq!(Live::HeldHostAlive as usize, 246);
        assert_eq!(LIVE_NAMES[246].0, "held_host_alive");
        assert!(!LIVE_NAMES[246].1.starts_with("reserved") && LIVE_NAMES[246].1.contains("off: such steps wait for a living host"));
        assert!(LIVE_ON[246].load(Ordering::Relaxed) && live_held_host_alive());
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nheld_host_alive = off\n");
        assert_eq!(live_file_value(&file, "held_host_alive"), Some(false));
    }

    /// docs/plans/2026-12-28/06 (PORT item 191): `fight_entered_step` (247) and `fight_copy_mark` (248) sit right after
    /// `held_host_alive`, on, added under the stamp `[defaults 2026-12-28f]`. The table's end and the exact stamp are pinned by
    /// `guest_team_as_host_ends_the_table` (this test was the end pin `fight_copy_mark_ends_the_table`).
    #[test]
    fn the_fight_mark_switches_sit_after_held_host_alive() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::FightEnteredStep as usize, Live::HeldHostAlive as usize + 1);
        for (which, at, name, off) in [
            (Live::FightEnteredStep, 247, "fight_entered_step", "off: a guest let in first is never marked by its own game"),
            (Live::FightCopyMark, 248, "fight_copy_mark", "off: a copy that lost the mark stays without it"),
        ] {
            assert_eq!(which as usize, at);
            assert_eq!(LIVE_NAMES[at].0, name);
            assert!(!LIVE_NAMES[at].1.starts_with("reserved") && LIVE_NAMES[at].1.contains(off), "{name}");
            assert!(LIVE_ON[at].load(Ordering::Relaxed), "{name}");
            let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n{name} = off\n");
            assert_eq!(live_file_value(&file, name), Some(false));
        }
        assert!(live_fight_entered_step() && live_fight_copy_mark());
    }

    /// docs/plans/2026-12-28/07 (PORT item 192): `scene_net_drain` (249) sits right after `fight_copy_mark`, on, added under the
    /// stamp `[defaults 2026-12-28g]`; docs/plans/2026-12-28/08 (PORT item 193): `rest_lock_guard` (250) right after it, on,
    /// under `[defaults 2026-12-28h]`. The table's end and the exact stamp are pinned by the newest switch's test,
    /// `guest_team_as_host_ends_the_table` (this test was the end pin `rest_lock_guard_ends_the_table`).
    #[test]
    fn the_rest_scene_switches_sit_after_fight_copy_mark() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::SceneNetDrain as usize, Live::FightCopyMark as usize + 1);
        for (which, at, name, off) in [
            (Live::SceneNetDrain, 249, "scene_net_drain", "off: they wait in the receive pool"),
            (Live::RestLockGuard, 250, "rest_lock_guard", "off: build 27"),
        ] {
            assert_eq!(which as usize, at);
            assert_eq!(LIVE_NAMES[at].0, name);
            assert!(!LIVE_NAMES[at].1.starts_with("reserved") && LIVE_NAMES[at].1.contains(off), "{name}");
            assert!(LIVE_ON[at].load(Ordering::Relaxed), "{name}");
            let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n{name} = off\n");
            assert_eq!(live_file_value(&file, name), Some(false));
        }
        assert!(live_scene_net_drain() && live_rest_lock_guard());
    }

    /// docs/plans/2026-12-28/09 (PORT item 194): `mount_real_branch` (251) sits right after `rest_lock_guard`, on, added under
    /// the stamp `[defaults 2026-12-28i]`; docs/plans/2026-12-28/10 (PORT item 195): `horse_no_jump` (252) and `horse_anchor`
    /// (253) right after it, on, under `[defaults 2026-12-28j]`. The table's end and the exact stamp are pinned by the newest
    /// switch's test, `guest_team_as_host_ends_the_table` (this test was the end pin `horse_anchor_ends_the_table`).
    #[test]
    fn the_riding_switches_sit_after_rest_lock_guard() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::MountRealBranch as usize, Live::RestLockGuard as usize + 1);
        for (which, at, name, off) in [
            (Live::MountRealBranch, 251, "mount_real_branch", "off: build 27 (the partner sits on the horse at once"),
            (Live::HorseNoJump, 252, "horse_no_jump", "off: build 27 (a two-frame floor"),
            (Live::HorseAnchor, 253, "horse_anchor", "off: build 27 (such a pair"),
        ] {
            assert_eq!(which as usize, at);
            assert_eq!(LIVE_NAMES[at].0, name);
            assert!(!LIVE_NAMES[at].1.starts_with("reserved") && LIVE_NAMES[at].1.contains(off), "{name}");
            assert!(LIVE_ON[at].load(Ordering::Relaxed), "{name}");
            let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n{name} = off\n");
            assert_eq!(live_file_value(&file, name), Some(false));
        }
        assert!(live_mount_real_branch() && live_horse_no_jump() && live_horse_anchor());
    }

    /// docs/plans/2026-12-28/11 (PORT item 196): `guest_script_rewards` (254), `owner_table_release` (255) and `guest_alone_watch`
    /// (256) sit right after `horse_anchor`, on, added under the stamp `[defaults 2026-12-28k]`. The table's end and
    /// the exact stamp are pinned by the newest switch's test, `guest_team_as_host_ends_the_table` (this test was the end pin
    /// `guest_alone_watch_ends_the_table`).
    #[test]
    fn the_guest_alone_switches_sit_after_horse_anchor() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::GuestScriptRewards as usize, Live::HorseAnchor as usize + 1);
        for (which, at, name, off) in [
            (Live::GuestScriptRewards, 254, "guest_script_rewards", "off: build 27 (only the host's copy"),
            (Live::OwnerTableRelease, 255, "owner_table_release", "off: build 27 (a claimed entry stays"),
            (Live::GuestAloneWatch, 256, "guest_alone_watch", "off: no lines"),
        ] {
            assert_eq!(which as usize, at);
            assert_eq!(LIVE_NAMES[at].0, name);
            assert!(!LIVE_NAMES[at].1.starts_with("reserved") && LIVE_NAMES[at].1.contains(off), "{name}");
            assert!(LIVE_ON[at].load(Ordering::Relaxed), "{name}");
            let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n{name} = off\n");
            assert_eq!(live_file_value(&file, name), Some(false));
        }
        assert!(live_guest_script_rewards() && live_owner_table_release() && live_guest_alone_watch());
    }

    /// docs/plans/2026-12-28/15 (PORT item 198): `guest_hand_waits` (257) sits right after `guest_alone_watch`, on, added under the
    /// stamp `[defaults 2026-12-28l]` (spec 12, PORT item 197, adds no switch); the table's end and the exact stamp are pinned by
    /// the newest switch's test, `guest_team_as_host_ends_the_table`.
    #[test]
    fn guest_hand_waits_sits_after_guest_alone_watch() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::GuestHandWaits as usize, Live::GuestAloneWatch as usize + 1);
        assert_eq!(Live::GuestHandWaits as usize, 257);
        let (name, text) = LIVE_NAMES[Live::GuestHandWaits as usize];
        assert_eq!(name, "guest_hand_waits");
        assert!(!text.starts_with("reserved") && text.contains("off: build 27 (only the host's hit"));
        assert!(live_guest_hand_waits());
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nguest_hand_waits = off\n");
        assert_eq!(live_file_value(&file, "guest_hand_waits"), Some(false));
    }

    /// docs/plans/2026-12-28/13 (PORT item 199): `story_flags_kept` (258) sits right after `guest_hand_waits`, on, added under the
    /// stamp `[defaults 2026-12-28m]`. (The spec's repair of flags older builds held back is spec 16's: `story_flag_repair`.)
    #[test]
    fn story_flags_kept_sits_after_guest_hand_waits() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::StoryFlagsKept as usize, Live::GuestHandWaits as usize + 1);
        assert_eq!(Live::StoryFlagsKept as usize, 258);
        let (name, text) = LIVE_NAMES[Live::StoryFlagsKept as usize];
        assert_eq!(name, "story_flags_kept");
        assert!(!text.starts_with("reserved") && text.contains("off: builds 23-28"));
        assert!(live_story_flags_kept());
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nstory_flags_kept = off\n");
        assert_eq!(live_file_value(&file, "story_flags_kept"), Some(false));
    }

    /// docs/plans/2026-12-28/14 (PORT item 200): `guest_random_waits` (259) and `guest_team_as_host` (260) sit right after
    /// `story_flags_kept`, both on, added under the stamp `[defaults 2026-12-28n]`. The table's end and the exact stamp are pinned by
    /// the newest switch's test, `story_flag_repair_ends_the_table`.
    #[test]
    fn the_guest_body_switches_sit_after_story_flags_kept() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        for (which, at, name) in [
            (Live::GuestRandomWaits, 259, "guest_random_waits"),
            (Live::GuestTeamAsHost, 260, "guest_team_as_host"),
        ] {
            assert_eq!(which as usize, at);
            assert_eq!(LIVE_NAMES[at].0, name);
            assert!(!LIVE_NAMES[at].1.starts_with("reserved") && LIVE_NAMES[at].1.contains("off: "));
            assert!(LIVE_ON[at].load(Ordering::Relaxed), "{name}");
            let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n{name} = off\n");
            assert_eq!(live_file_value(&file, name), Some(false));
        }
        assert_eq!(Live::GuestRandomWaits as usize, Live::StoryFlagsKept as usize + 1);
    }

    /// docs/plans/2026-12-28/16 (PORT item 201): `story_flag_repair` (261) sits right after `guest_team_as_host`, on, added under
    /// the stamp `[defaults 2026-12-28o]`. This is the newest switch's test: it pins the table's end (261, 262 entries) and the
    /// exact stamp; a later switch moves both pins to its own test (and calls this one
    /// `story_flag_repair_sits_after_guest_team_as_host`).
    #[test]
    fn story_flag_repair_ends_the_table() {
        assert_eq!(LIVE_NAMES.len(), LIVE_ON.len());
        assert_eq!(Live::StoryFlagRepair as usize, Live::GuestTeamAsHost as usize + 1);
        assert_eq!(Live::StoryFlagRepair as usize, 261);
        let (name, text) = LIVE_NAMES[Live::StoryFlagRepair as usize];
        assert_eq!(name, "story_flag_repair");
        assert!(!text.starts_with("reserved") && text.contains("off: "));
        assert!(live_story_flag_repair());
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nstory_flag_repair = off\n");
        assert_eq!(live_file_value(&file, "story_flag_repair"), Some(false));
        assert_eq!(LIVE_NAMES.len(), 262);
        assert_eq!(Live::StoryFlagRepair as usize, LIVE_NAMES.len() - 1);
        assert_eq!(LIVE_FILE_STAMP, "[defaults 2026-12-28o]");
    }

    /// Spec 2026-12-28/04 decision 5: a guest's own type counts where a script asks for the host and a phantom alike; a lever
    /// for the owner alone sees an owner (type 0 only); everything else is left to `no_coop_phantoms`.
    #[test]
    fn own_type_kept_only_when_both_are_asked() {
        for (chr_type, vanilla) in [(0, false), (1, true), (17, false)] {
            assert_eq!(own_type_answer(OwnType::Own, chr_type, 0, 1.0, vanilla), Some(vanilla));
            assert_eq!(own_type_answer(OwnType::Hidden, chr_type, 0, 1.0, vanilla), None);
            assert_eq!(own_type_answer(OwnType::Helper, chr_type, 0, 1.0, vanilla), None);
        }
        assert_eq!(own_type_answer(OwnType::Owner, 0, 0, 1.0, false), Some(true));
        assert_eq!(own_type_answer(OwnType::Owner, 0, 0, 0.0, true), Some(false), "\"is not type 0\" reads no");
        assert_eq!(own_type_answer(OwnType::Owner, 1, 0, 1.0, true), None);
        // No phantom seen: a count of 0.
        assert!(!compare_count(0.0, 0, 1.0) && compare_count(0.0, 0, 0.0) && compare_count(0.0, 3, 1.0));
    }

    /// docs/plans/2026-12-09/08 decision 4: a guest's grace whose block is not loaded answers usable 0; a loaded one, an
    /// unknown block or loaded list, the host, or the switch off keep the game's answer.
    #[test]
    fn an_unloaded_grace_is_unusable() {
        let loaded = [0x0b00_0000u32, 0x0a00_0000];
        assert_eq!(unloaded_grace_answer(true, true, Some(0x0b01_0000), Some(&loaded), 1), 0, "the Roundtable's exit grace");
        assert_eq!(unloaded_grace_answer(true, true, Some(0x0b00_0000), Some(&loaded), 1), 1);
        assert_eq!(unloaded_grace_answer(true, true, None, Some(&loaded), 1), 1);
        assert_eq!(unloaded_grace_answer(true, true, Some(0x0b01_0000), None, 1), 1);
        assert_eq!(unloaded_grace_answer(true, false, Some(0x0b01_0000), Some(&loaded), 1), 1, "the host");
        assert_eq!(unloaded_grace_answer(false, true, Some(0x0b01_0000), Some(&loaded), 1), 1, "switch off");
    }

    /// Same spec: the hooks' installs follow the switch file read at install (as `rejoin_watch_off_at_start`): only an
    /// explicit `off` under the current stamp counts.
    #[test]
    fn fast_enemy_sync_and_smooth_enemy_off_at_start_read_only_an_explicit_off() {
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nfast_enemy_sync = off\nsmooth_enemy = off\n");
        assert_eq!(live_file_value(&file, "fast_enemy_sync"), Some(false));
        assert_eq!(live_file_value(&file, "smooth_enemy"), Some(false));
        let none = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n");
        assert_eq!(live_file_value(&none, "fast_enemy_sync"), None);
        assert_eq!(live_file_value(&none, "smooth_enemy"), None);
    }

    /// Spec 05: the cleanup hook's install follows the switch file read at install for `join_rebuild` too (as
    /// `rejoin_watch_off_at_start`): only an explicit `off` under the current stamp counts.
    #[test]
    fn join_rebuild_off_at_start_reads_only_an_explicit_off() {
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\njoin_rebuild = off\n");
        assert_eq!(live_file_value(&file, LIVE_NAMES[Live::JoinRebuild as usize].0), Some(false));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "join_rebuild"), None);
    }

    /// Review 2026-12-07 (spec 03), 2026-12-28/04: the region tests' hooks follow the switch file read at install: only an
    /// explicit `off` for both of their switches, under the current stamp, leaves them unhooked.
    #[test]
    fn the_region_tests_are_unhooked_only_when_both_switches_are_off() {
        let file = |lines: &str| format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n{lines}");
        assert!(place_rules_off(&file("party_place = off\nboss_start_any_player = off\n")));
        assert!(!place_rules_off(&file("party_place = off\n")), "a boss start still counts a guest");
        assert!(!place_rules_off(&file("boss_start_any_player = off\n")));
        assert!(!place_rules_off(&file("party_place = on\nboss_start_any_player = off\n")));
        assert!(!place_rules_off(&file("")));
        assert!(LIVE_NAMES[Live::BossStartAnyPlayer as usize].1.contains("not hooked"));
    }

    /// docs/plans/2026-12-07c/07 review fix: `melina_mirror`'s hook set follows the switch file read at install (as
    /// `melina_watch_off_at_start`): only an explicit `off` under the current stamp counts.
    #[test]
    fn melina_mirror_off_at_start_reads_only_an_explicit_off() {
        let file = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nmelina_mirror = off\n");
        assert_eq!(live_file_value(&file, LIVE_NAMES[Live::MelinaMirror as usize].0), Some(false));
        let on = format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\nmelina_mirror = on\n");
        assert_eq!(live_file_value(&on, "melina_mirror"), Some(true));
        assert_eq!(live_file_value(&format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n"), "melina_mirror"), None);
        assert!(LIVE_NAMES[Live::MelinaMirror as usize].1.contains("off in this file at start: build 23's hooks"));
    }

    /// Spec 06 item 7 and its review: the warp line's caller. Inside the game image an rva; outside it "this mod":
    /// inside this mod's image, inside the go-home hook's trampoline (build 20's G:9784: a return 10 bytes into it, an
    /// address in neither image), or elsewhere with the address; no game image size: the old wrapped rva.
    #[test]
    fn the_warp_line_names_its_caller() {
        let game = (0x1_4000_0000, 0x500_0000);
        let own = (0x7ff8_0000_0000, 0x80_0000);
        let tramp = 0x294_ff06_60cd;
        assert_eq!(warp_caller_text(0x1_405f_9000, game, own, tramp), "caller rva 0x5f9000");
        assert_eq!(warp_caller_text(0x7ff8_0012_3456, game, own, tramp), "caller: this mod");
        assert_eq!(
            warp_caller_text(0x294_ff06_60d7, game, own, tramp),
            "caller: this mod (the go-home wrapper's call, run from this mod's go-home hook)",
            "G:9784's return address, 10 bytes into the trampoline"
        );
        assert_eq!(
            warp_caller_text(0x294_ff06_60d7, game, own, 0),
            "caller: this mod (0x294ff0660d7, outside the game image)",
            "outside both images, the trampoline not known yet"
        );
        assert_eq!(
            warp_caller_text(0x294_ff06_610d, game, own, tramp),
            "caller: this mod (0x294ff06610d, outside the game image)",
            "past the trampoline's span"
        );
        assert_eq!(warp_caller_text(0x7ff9_0000_0010, game, own, tramp), "caller: this mod (0x7ff900000010, outside the game image)");
        assert_eq!(warp_caller_text(0x1_4500_0000, game, own, tramp), "caller: this mod (0x145000000, outside the game image)", "one past the end");
        assert_eq!(warp_caller_text(0x1_405f_9000, (0x1_4000_0000, 0), own, tramp), "caller rva 0x5f9000");
        assert_eq!(warp_caller_text(0x7ff8_0012_3456, (0x1_4000_0000, 0), (0, 0), 0), format!("caller rva {:#x}", 0x7ff8_0012_3456usize - 0x1_4000_0000));
    }

    /// Review of spec 05: the switch file read at install. Off with this build's stamp keeps the hooks out; no stamp
    /// (older defaults, rewritten later), no line, or a value it cannot read leaves them in; the last line wins.
    #[test]
    fn the_switch_file_is_read_for_one_switch_at_start() {
        let file = |body: &str| format!("# unseamless-coop live switches {LIVE_FILE_STAMP}\n{body}");
        assert_eq!(live_file_value(&file("melina_watch = off    # log only\n"), "melina_watch"), Some(false));
        assert_eq!(live_file_value(&file("melina_watch = on\n"), "melina_watch"), Some(true));
        assert_eq!(live_file_value(&file("melina_watch = on\nmelina_watch = 0\n"), "melina_watch"), Some(false));
        assert_eq!(live_file_value(&file("melina_watch = maybe\n"), "melina_watch"), None);
        assert_eq!(live_file_value(&file("other = off\n# melina_watch = off\n"), "melina_watch"), None);
        assert_eq!(live_file_value("melina_watch = off\n", "melina_watch"), None, "older defaults");
    }

    /// A host that keeps its session reads "no count" between two guests: the next guest's lower count is a new
    /// baseline, not a rest.
    #[test]
    fn a_guest_back_with_a_lower_rest_count_resets_nothing() {
        // First guest: baseline 2, then it rests once.
        assert_eq!(rests_step(u32::MAX, 2), (2, false));
        assert_eq!(rests_step(2, 3), (3, true));
        assert_eq!(rests_step(3, 3), (3, false));
        // It leaves (nothing read), the next one comes with 0: no reset on the way.
        let (gone, changed) = rests_step(2, u32::MAX);
        assert_eq!((gone, changed), (u32::MAX, false));
        assert_eq!(rests_step(gone, 0), (0, false));
        assert_eq!(rests_step(0, 1), (1, true));
    }

    #[test]
    fn a_hosts_dropped_reset_is_still_published() {
        assert!(dropped_reset_publishes(true, ResetOf::REST), "the guests' copies of the host's world were not reset by its load");
        assert!(!dropped_reset_publishes(false, ResetOf::REST), "a guest's own load reset its world");
        assert!(!dropped_reset_publishes(true, ResetOf::JOIN), "the guest that joined ran its own");
    }

    /// The host sits in its own Melina scene: a guest's rest and a guest's join both wait for it and run as one reset.
    #[test]
    fn a_joins_reset_waits_with_the_rests() {
        let both = ResetOf::REST.with(ResetOf::JOIN);
        assert_eq!(both, ResetOf::JOIN.with(ResetOf::REST));
        assert!(both.rest && both.join && dropped_reset_publishes(true, both));
        // The switch `rest_resets` off: only the rest's part goes.
        assert_eq!(both.without_rests(), Some(ResetOf::JOIN));
        assert_eq!(ResetOf::REST.without_rests(), None);
    }
}

#[cfg(test)]
mod grace_readback_tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Spec 12: env 37 / 38 get the same entity pointer (the dispatcher's local) for every grace; two graces' answers
    /// must not share a change key.
    #[test]
    fn the_grace_log_key_differs_per_entity() {
        let (rcx, rdx) = (0x0000_00a1_2345_6f58, 0x0000_00a1_2345_6f58);
        assert_ne!(grace_log_key(rcx, rdx, 1_042_361_950), grace_log_key(rcx, rdx, 1_042_361_951));
        assert_ne!(grace_log_key(rcx, rdx, 1_042_361_950), grace_log_key(rcx, rdx, 0));
        assert_eq!(grace_log_key(rcx, rdx, 7), grace_log_key(rcx, rdx, 7));
        // Distinct pointers still give distinct keys for the same entity.
        assert_ne!(grace_log_key(rcx, rdx, 7), grace_log_key(rcx + 8, rdx, 7));
    }

    #[test]
    fn the_level_is_read_only_with_the_grace_list_there() {
        assert!(grace_pointers_ok(0x7ff6_0000_1000, 0x7ff6_0000_2000));
        // A null manager (its +0x88 read as 0 by peek) or a null database: no call.
        assert!(!grace_pointers_ok(0, 0));
        assert!(!grace_pointers_ok(0x7ff6_0000_1000, 0));
        assert!(!grace_pointers_ok(0x7ff6_0000_1000, 0x88));
        assert_eq!(readback_level_text(Some(1), true), "1");
        assert_eq!(readback_level_text(None, false), "? (no grace list in this game right now)");
        assert_eq!(readback_level_text(None, true), "? (the level function does not read as expected)");
    }

    /// docs/plans/2026-12-06/13-session-side-fixes.md item 4: the read-back says whether the repair took.
    #[test]
    fn the_repair_read_back_says_whether_it_took() {
        assert_eq!(
            repair_item_text(Some(Some([0, 1, 2]))),
            "database item +0x10 0 +0x11 1 +0x12 2 (in this game's list) — repair took",
            "live 2026-12-10: seven graces read so and were said not to have taken"
        );
        assert_eq!(
            repair_item_text(Some(Some([0, 0, 0xff]))),
            "database item +0x10 0 +0x11 0 +0x12 -1 (in this game's list) — repair did not take"
        );
        assert_eq!(repair_item_text(Some(None)), "not in this game's list — repair did not take");
        assert!(repair_item_text(None).ends_with("repair ?"));
    }

    /// docs/plans/2026-12-08/13 decision 2: with the repair off, the "missing" line names whether the grace is in this
    /// game's list and its bytes (build 24's case: in the list, usable 1, +0x10 0).
    #[test]
    fn the_missing_probe_names_the_list_with_the_repair_off() {
        assert_eq!(repair_probe_text(Some(Some([0, 1, 4]))), "in this game's list: yes, +0x10 0 +0x11 usable 1 +0x12 4");
        assert_eq!(repair_probe_text(Some(None)), "in this game's list: no");
        assert!(repair_probe_text(None).starts_with("in this game's list: ?"));
    }

    #[test]
    fn a_repair_is_read_back_once_after_3_s() {
        let t0 = Instant::now();
        let mut list = Vec::new();
        readback_push(&mut list, (18001951, 71801, t0));
        readback_push(&mut list, (18001952, 71802, t0 + Duration::from_secs(1)));
        assert!(readback_due(&mut list, t0 + Duration::from_millis(2_999)).is_empty(), "too early");
        assert_eq!(readback_due(&mut list, t0 + Duration::from_secs(3)), vec![(18001951, 71801)]);
        assert!(readback_due(&mut list, t0 + Duration::from_millis(3_500)).is_empty(), "each comes out once");
        assert_eq!(readback_due(&mut list, t0 + Duration::from_secs(10)), vec![(18001952, 71802)]);
        assert!(list.is_empty());
        // Due ones come out in order.
        readback_push(&mut list, (1, 10, t0));
        readback_push(&mut list, (2, 20, t0 + Duration::from_secs(1)));
        assert_eq!(readback_due(&mut list, t0 + Duration::from_secs(5)), vec![(1, 10), (2, 20)]);
    }

    #[test]
    fn the_read_back_list_keeps_the_newest_eight() {
        let t0 = Instant::now();
        let mut list = Vec::new();
        for i in 0..10u32 {
            readback_push(&mut list, (i, 100 + i, t0));
        }
        assert_eq!(list.len(), GRACE_READBACK_MAX);
        let due = readback_due(&mut list, t0 + GRACE_READBACK_AFTER);
        assert_eq!(due.first(), Some(&(2, 102)), "the two oldest were dropped");
        assert_eq!(due.last(), Some(&(9, 109)));
    }
}

#[cfg(test)]
mod owner_join_tests {
    use super::*;

    #[test]
    fn owner_gaps_counts_blocks_without_an_owner() {
        assert_eq!(owner_gaps(&[]), (0, 0));
        assert_eq!(owner_gaps(&[(0x3c2c_2400, 7), (0x3c2b_2400, 9)]), (2, 0));
        assert_eq!(owner_gaps(&[(0x3c2c_2400, 7), (0x3c2b_2400, 0)]), (2, 1));
    }

    #[test]
    fn a_join_asks_only_when_the_table_is_missing_or_has_gaps() {
        assert!(join_must_ask(0, 0));
        assert!(!join_must_ask(2, 0));
        assert!(join_must_ask(2, 1));
    }
}

#[cfg(test)]
mod script_watch_tests {
    use super::*;

    /// Spec 2026-12-08/14 decision 1: outside a session a world condition writes 2 lines a load per key and 50 a load in
    /// all; each cap once a load; a new load starts over. In a session every change is written (review: a proof is often
    /// a key's third or later change of a load).
    #[test]
    fn condition_lines_are_capped_per_key_and_outside_a_session() {
        use unseamless_core::log_budget::Admit;
        let mut b = ConditionBudget { solo: Default::default(), keys: Default::default() };
        let k = condition_key("is my world", 90005620, 3, 1, Some(0x0A01_0000));
        assert_eq!(condition_steps(&mut b, k, false, 1), (Admit::Write, Admit::Write));
        assert_eq!(condition_steps(&mut b, k, false, 1), (Admit::Write, Admit::Write));
        assert_eq!(condition_steps(&mut b, k, false, 1), (Admit::Write, Admit::Cap));
        assert_eq!(condition_steps(&mut b, k, false, 1), (Admit::Write, Admit::Skip));
        assert_eq!(condition_steps(&mut b, k, false, 2), (Admit::Write, Admit::Write), "a new load");
        // The review's case (build 24, guest G2, load L16): event 9005800's own-world verdict changed 7 times in one load
        // while the players walked through its fog; in a session every change is written.
        let fog = condition_key("is my world (now)", 9005800, 65535, 1, Some(0x0A00_0000));
        let mut b = ConditionBudget { solo: Default::default(), keys: Default::default() };
        for change in 1..=7 {
            assert_eq!(condition_steps(&mut b, fog, true, 16), (Admit::Write, Admit::Write), "change {change} in a session");
        }
        let mut b = ConditionBudget { solo: Default::default(), keys: Default::default() };
        for i in 0..50u16 {
            let k = condition_key("is my world", 9005822, i, 0, None);
            assert_eq!(condition_steps(&mut b, k, false, 1), (Admit::Write, Admit::Write));
        }
        let k = condition_key("is my world", 9005822, 99, 0, None);
        assert_eq!(condition_steps(&mut b, k, false, 1), (Admit::Cap, Admit::Skip));
        assert_eq!(condition_steps(&mut b, k, false, 1), (Admit::Skip, Admit::Skip));
        assert_eq!(condition_steps(&mut b, k, true, 1), (Admit::Write, Admit::Write), "in a session every line");
    }

    /// The m18 copy of a shared common script (same event, slot and operands, another map block) is its own key; with
    /// no block (the switch off, or no script event) the key is build 19's.
    #[test]
    fn the_condition_key_differs_by_block() {
        let chapel = condition_key("is my world", 90005620, 3, 0, Some(0x0A01_0000));
        let graveyard = condition_key("is my world", 90005620, 3, 0, Some(0x1200_0000));
        assert_ne!(chapel, graveyard);
        assert_eq!(chapel, condition_key("is my world", 90005620, 3, 0, Some(0x0A01_0000)));
        // Blocks that differ only in their high byte (a plain shift by 40 would have dropped it) still differ.
        assert_ne!(condition_key("x", 1, 0, 0, Some(0x1200_0000)), condition_key("x", 1, 0, 0, Some(0x0A00_0000)));
        let old = condition_key("is my world", 90005620, 3, 0, None);
        assert_eq!(old, ("is my world", (90005620u64 << 32) ^ (3u64 << 16), 0));
        assert_ne!(condition_key("a", 1, 0, 0, None), condition_key("b", 1, 0, 0, None));
    }

    /// A talk answer is written the first time it is seen in a load; the next load writes it again; the per-load cap
    /// writes one cap line and then nothing.
    #[test]
    fn a_talk_answer_is_logged_once_per_load() {
        let mut budget = TalkBudget::default();
        let key = (0x7ff0_1234_0000u64, 15, 1);
        assert_eq!(budget.admit(3, key), TalkAdmit::Log);
        assert_eq!(budget.admit(3, key), TalkAdmit::Skip);
        // The other answer of the same question is its own line.
        assert_eq!(budget.admit(3, (key.0, 15, 0)), TalkAdmit::Log);
        assert_eq!(budget.admit(3, (key.0, 15, 1)), TalkAdmit::Skip);
        // A new load starts over.
        assert_eq!(budget.admit(4, key), TalkAdmit::Log);
        // The cap: TALK_LOAD_MAX lines, one cap line, then nothing (a seen key stays quiet).
        let mut budget = TalkBudget::default();
        for i in 0..TALK_LOAD_MAX {
            assert_eq!(budget.admit(9, (1, i, 0)), TalkAdmit::Log);
        }
        assert_eq!(budget.admit(9, (2, 0, 0)), TalkAdmit::Cap);
        assert_eq!(budget.admit(9, (2, 1, 0)), TalkAdmit::Skip);
        assert_eq!(budget.admit(9, (1, 0, 0)), TalkAdmit::Skip);
        assert_eq!(budget.admit(10, (2, 0, 0)), TalkAdmit::Log);
    }

    /// Spec 2026-12-07c/11 decision 1 (`log_budgets`): outside a talk window a load writes at most 400 lines and one
    /// script (ESD id, block) at most 60 of them, each cap with one line; a new load starts both over; a seen answer stays
    /// quiet.
    #[test]
    fn talk_budget_per_load_and_per_script() {
        let mut b = TalkBudget::default();
        let grace = (1000, 0x0a00_0000);
        for i in 0..TALK_SCRIPT_LINES {
            assert_eq!(b.admit_scoped(5, (1, i, 0), grace, None), ScopedAdmit::Log);
        }
        assert_eq!(b.admit_scoped(5, (1, 999, 0), grace, None), ScopedAdmit::ScriptCap, "the script's 61st line");
        assert_eq!(b.admit_scoped(5, (1, 1000, 0), grace, None), ScopedAdmit::Skip, "one cap line per script and load");
        assert_eq!(b.admit_scoped(5, (1, 0, 0), grace, None), ScopedAdmit::Skip, "seen");
        // The same ESD id in another block is another script.
        assert_eq!(b.admit_scoped(5, (2, 0, 0), (1000, 0x0b00_0000), None), ScopedAdmit::Log);
        // Other scripts fill the load's 400.
        let mut written = TALK_SCRIPT_LINES + 1;
        let mut script = 2000;
        while written < TALK_LOAD_LINES {
            for i in 0..TALK_SCRIPT_LINES {
                if written == TALK_LOAD_LINES {
                    break;
                }
                assert_eq!(b.admit_scoped(5, (3, script as u32 * 100 + i, 0), (script, 0), None), ScopedAdmit::Log);
                written += 1;
            }
            script += 1;
        }
        assert_eq!(b.admit_scoped(5, (9, 1, 0), (9, 9), None), ScopedAdmit::LoadCap);
        assert_eq!(b.admit_scoped(5, (9, 2, 0), (9, 9), None), ScopedAdmit::Skip);
        // The next load: the grace script writes again.
        assert_eq!(b.admit_scoped(6, (1, 999, 0), grace, None), ScopedAdmit::Log);
        // Build 23's per-load cap is unchanged for the switch off.
        assert_eq!(TALK_LOAD_MAX, 300);
        assert_eq!(talk_scope_text(1000, Some(0x0a00_0000)), "1000/0xa000000");
        assert_eq!(talk_id_text(1000, None), "ESD 1000 block ?");
    }

    /// Spec 2026-12-07c/11 decision 1: the 30 s after a talk command 128 have their own 300 lines, apart from the load's
    /// and the script's budgets (a full grace script still writes in the window); a new command 128 opens a new window.
    #[test]
    fn the_128_window_has_its_own_allowance() {
        use std::time::Duration;
        assert_eq!(talk_window(Some((4, Duration::from_secs(29)))), Some(4));
        assert_eq!(talk_window(Some((4, Duration::from_secs(30)))), Some(4));
        assert_eq!(talk_window(Some((4, Duration::from_secs(31)))), None);
        assert_eq!(talk_window(None), None);
        let mut b = TalkBudget::default();
        let melina = (1000, 0x0a00_0000);
        // The script's load budget used up outside the window.
        for i in 0..TALK_SCRIPT_LINES {
            assert_eq!(b.admit_scoped(7, (1, i, 0), melina, None), ScopedAdmit::Log);
        }
        assert_eq!(b.admit_scoped(7, (1, 500, 0), melina, None), ScopedAdmit::ScriptCap);
        // In window 1: its own 300.
        for i in 0..TALK_WINDOW_LINES {
            assert_eq!(b.admit_scoped(7, (2, i, 0), melina, Some(1)), ScopedAdmit::Log);
        }
        assert_eq!(b.admit_scoped(7, (2, 900, 0), melina, Some(1)), ScopedAdmit::WindowCap);
        assert_eq!(b.admit_scoped(7, (2, 901, 0), melina, Some(1)), ScopedAdmit::Skip);
        // The window's lines did not use the load's 400: another script still writes outside it.
        assert_eq!(b.admit_scoped(7, (3, 0, 0), (2000, 0), None), ScopedAdmit::Log);
        // A new talk command 128: a new window, even across a load.
        assert_eq!(b.admit_scoped(8, (2, 902, 0), melina, Some(2)), ScopedAdmit::Log);
    }

    /// Review of spec 2026-12-07c/11: with `log_budgets` the talk lines are counted apart from the 8000-line condition log
    /// (6000 talk lines would have filled it and silenced both kinds); the switch off keeps build 23's shared count.
    #[test]
    fn talk_lines_do_not_fill_the_condition_log() {
        assert!(talk_apart("talk question", true));
        assert!(!talk_apart("talk question", false), "switch off: build 23");
        assert!(!talk_apart("is my world", true), "the world conditions stay in the condition log");
        assert!(condition_room(CONDITION_LOG_MAX - 1, false));
        assert!(!condition_room(CONDITION_LOG_MAX, false), "the condition log full");
        assert!(condition_room(CONDITION_LOG_MAX, true), "a talk line apart still has room");
    }

    /// Review of spec 2026-12-07c/11: the TalkScript behind a talk env is followed only for an aligned user-space address
    /// (and, in the game, only inside memory the OS reported readable in the last second).
    #[test]
    fn a_talk_script_pointer_is_followed_only_when_plausible() {
        assert!(talk_script_plausible(0x7ff4_1234_5670));
        assert!(!talk_script_plausible(0), "null");
        assert!(!talk_script_plausible(0xFFF8), "below user space");
        assert!(!talk_script_plausible(0x7ff4_1234_5674), "misaligned");
        assert!(!talk_script_plausible(0xFFFF_8000_0000_0000), "kernel space");
        assert_eq!(TALK_SCRIPT_READ, 0x58 + 4, "up to the block");
    }
}

#[cfg(test)]
mod story_rest_tests {
    use super::*;

    const GATEFRONT: u32 = STORY_REST_GRACES[5];

    /// Spec 2026-12-09/01 (reserved `guest_rest_story`): the guest-rest probe's pure parts. Build 25's guest rest read
    /// respawn id 1042372950 at Gatefront (grace 6); a grace that is none of event 950's is not watched.
    #[test]
    fn the_guest_rest_probe_names_the_grace_and_waits_for_the_reset() {
        assert_eq!(story_grace_index(1_042_372_950), Some(5));
        assert_eq!(story_grace_index(STORY_REST_GRACES[0] + 1000), Some(0));
        assert_eq!(story_grace_index(18_002_951), None);
        assert_eq!(story_grace_index(5), None);
        let s = std::time::Duration::from_secs;
        assert!(!guest_rest_probe_due(s(3), None));
        assert!(!guest_rest_probe_due(s(5), Some(s(2))));
        assert!(guest_rest_probe_due(s(9), Some(GUEST_REST_AFTER_RESET)));
        assert!(guest_rest_probe_due(GUEST_REST_MAX, None));
        // Asked only in a later generation of the same load, after the rest.
        assert!(asked_after_rest(Some(((2, 5), true)), (2, 4)));
        assert!(!asked_after_rest(Some(((2, 4), true)), (2, 4)), "the generation of the rest itself");
        assert!(!asked_after_rest(Some(((2, 5), false)), (2, 4)), "its last test before the rest");
        assert!(!asked_after_rest(Some(((3, 0), true)), (2, 4)), "another load");
        assert!(!asked_after_rest(None, (2, 4)), "never asked (build 25's guest in L2)");
    }

    fn rest() -> StoryRest {
        StoryRest { event: 950, ..StoryRest::default() }
    }

    /// Review of spec 05: a restart of the event that no counted world reset started (a solo rest, or the host's own
    /// rest before a guest joined) is found by the gap in its tests, and writes its first answers again.
    #[test]
    fn a_restart_the_mod_did_not_run_is_a_new_generation() {
        let t = std::time::Instant::now();
        let ms = |n: u64| t + std::time::Duration::from_millis(n);
        let mut s = rest();
        let world = StoryTest::MyWorld { verdict: true, resting: Some(true) };
        s.note((4, 2), t, world);
        assert!(s.take_line().unwrap().contains("reset generation L4.2.0:"));
        // The 3 s wait: a test every frame, the same answers, no line.
        for f in 1..180 {
            s.note((4, 2), ms(f * 16), world);
        }
        assert_eq!(s.take_line(), None);
        // A rest 20 s later restarts it with the same answers: a new line.
        s.note((4, 2), ms(23_000), world);
        assert!(s.take_line().unwrap().contains("reset generation L4.2.1:"));
        // A counted reset starts the count over.
        s.note((4, 3), ms(23_016), world);
        assert!(s.take_line().unwrap().contains("reset generation L4.3.0:"));
    }

    /// The host at Gatefront in build 20 (H:20346-20438): resting, within 2 m of grace 6, "my world" 1: event 950
    /// passes without the counter (grace 6 needs none).
    #[test]
    fn a_rest_at_gatefront_passes_without_the_counter() {
        let t = std::time::Instant::now();
        let mut s = rest();
        s.note((3, 1), t, StoryTest::MyWorld { verdict: true, resting: Some(true) });
        for (i, g) in STORY_REST_GRACES.iter().enumerate() {
            s.note((3, 1), t, StoryTest::Distance { target: *g, verdict: i == 5 });
        }
        s.note((3, 1), t, StoryTest::Value { flag: STORY_REST_COUNTER, compare: 0, target: 2, verdict: false });
        s.note((3, 1), t, StoryTest::Value { flag: STORY_REST_COUNTER, compare: 4, target: 3, verdict: false });
        assert_eq!(story_rest_passes(&s.now), Some(true));
        let line = s.take_line().expect("the generation's first line");
        assert_eq!(
            line,
            "solo_rules: story rest event 950, reset generation L3.1.0: my world 1, resting (9000) 1, near grace 1 0 2 0 3 0 4 0 5 0 6 1 7 0 8 0, counter 955 (==2) 0 (>=3) 0 -> passes"
        );
        // Nothing changed: no second line in this generation.
        assert_eq!(s.take_line(), None);
    }

    /// The guest's rest in build 20 (G:19865, 5698): resting by the grace, but "my world" reads 0 on a Client: the
    /// event ends; a grace that needs the counter fails on it too.
    #[test]
    fn a_guest_fails_only_on_my_world() {
        let t = std::time::Instant::now();
        let mut s = rest();
        s.note((2, 0), t, StoryTest::MyWorld { verdict: false, resting: Some(true) });
        s.note((2, 0), t, StoryTest::Distance { target: GATEFRONT, verdict: true });
        assert_eq!(story_rest_passes(&s.now), Some(false));
        assert!(s.take_line().unwrap().ends_with("-> ends (unless a test changes inside its 3 s wait)"));
        // Grace 1 (needs the counter) with my world and resting: the counter decides.
        let mut s = rest();
        s.note((2, 0), t, StoryTest::MyWorld { verdict: true, resting: Some(true) });
        for g in STORY_REST_GRACES {
            s.note((2, 0), t, StoryTest::Distance { target: g, verdict: g == STORY_REST_GRACES[0] });
        }
        assert_eq!(story_rest_passes(&s.now), None, "the counter was not asked yet");
        s.note((2, 0), t, StoryTest::Value { flag: STORY_REST_COUNTER, compare: 0, target: 2, verdict: false });
        s.note((2, 0), t, StoryTest::Value { flag: STORY_REST_COUNTER, compare: 4, target: 3, verdict: false });
        assert_eq!(story_rest_passes(&s.now), Some(false));
        s.note((2, 0), t, StoryTest::Value { flag: STORY_REST_COUNTER, compare: 4, target: 3, verdict: true });
        assert_eq!(story_rest_passes(&s.now), Some(true));
    }

    /// Every restart generation writes its first answers even when they equal the last generation's; inside a
    /// generation only a change writes.
    #[test]
    fn each_generation_writes_its_first_answers_then_only_changes() {
        let t = std::time::Instant::now();
        let mut s = rest();
        assert_eq!(s.take_line(), None, "nothing asked");
        let quick = |s: &mut StoryRest, g: StoryGen, resting: bool| {
            s.note(g, t, StoryTest::MyWorld { verdict: false, resting: Some(resting) });
        };
        quick(&mut s, (1, 0), false);
        assert!(s.take_line().is_some());
        quick(&mut s, (1, 0), false);
        assert_eq!(s.take_line(), None);
        quick(&mut s, (1, 0), true);
        assert!(s.take_line().unwrap().contains("resting (9000) 1"));
        // A followed reset: the same answers, a new generation, one more line.
        quick(&mut s, (1, 1), true);
        let line = s.take_line().unwrap();
        assert!(line.contains("reset generation L1.1.0"), "{line}");
        // A load: the generation starts over, the earlier answers are forgotten.
        s.note((2, 1), t, StoryTest::Distance { target: GATEFRONT, verdict: true });
        assert_eq!(s.now.my_world, None);
        assert_eq!(s.now.near[5], Some(true));
    }

    /// Other events' counters and other distance targets are kept apart.
    #[test]
    fn other_tests_are_named_or_left_out() {
        let t = std::time::Instant::now();
        let mut s = rest();
        s.note((1, 0), t, StoryTest::Distance { target: 1_234, verdict: true });
        s.note((1, 0), t, StoryTest::Value { flag: 4_000, compare: 0, target: 2, verdict: true });
        s.note((1, 0), t, StoryTest::Value { flag: STORY_REST_COUNTER, compare: 1, target: 7, verdict: true });
        assert_eq!(s.now.other, Some((1_234, true)));
        assert_eq!(s.now.counter_two, None);
        assert_eq!(s.now.counter_three, None);
        assert!(s.take_line().unwrap().contains(", near entity 1234 1,"));
    }

    #[test]
    fn kleene_and_or() {
        assert_eq!(all3(&[Some(true), None]), None);
        assert_eq!(all3(&[Some(false), None]), Some(false));
        assert_eq!(all3(&[Some(true), Some(true)]), Some(true));
        assert_eq!(any3(&[Some(false), None]), None);
        assert_eq!(any3(&[Some(true), None]), Some(true));
        assert_eq!(any3(&[Some(false), Some(false)]), Some(false));
        assert!(story_rest_event(950));
        assert!(!story_rest_event(951));
    }
}
