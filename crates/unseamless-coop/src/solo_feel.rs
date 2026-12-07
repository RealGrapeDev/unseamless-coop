//! Fork (2026-12-03): single-player feel inside a session (docs/SEAMLESS-PLAN.md, owner's answers of 2026-12-02:
//! "Fix all the problems the survey found", flasks as in solo, cutscenes kept, no distance limit, personal items kept
//! at home, a guest's pass-time reaches the host, no refused spells, full runes, spirit ashes allowed, the guest
//! arrives home as it left). Every change has its own live switch (solo_rules.rs, all on by default).
//!
//! Static analysis of 2.7.2.0 (docs/PORT-2.7.2.0.md item 75 lists every site and what it decides):
//! - byte patches at call sites that ask "is this multiplayer / am I a guest" (answered as in single player);
//! - the home restore (`CreateDrawPlan` 0x140AFD940): back in its own world with `GameMan+0xB29` set, the game
//!   restores HP/FP/flasks/items from a home record our instant join never wrote; marking it as "came back from a
//!   pseudo world" (B29 = 0, B59 = 1) skips the restore and the full refill both, so the live state is kept;
//! - personal flag groups (400/700/710/720: NPC gifts, key items, event items) re-pointed to the guest's own save
//!   after each flag world mode switch, with the game's own call (`0x1405FADF0(flagman, group, own index)`);
//! - a guest's pass-time request (`0x140644750`, dropped on a guest) sent to the host through the lobby data;
//! - a save right after each pickup (`0x14067B720(0)`: the request without the 60 s limit).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState, WorldAreaTime};
use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_jmp_back};

use crate::solo_rules::{Live, live, live_patch};

const GAME_MAN_OFFSET: usize = 0x1_43d7_09a8 - 0x1_4000_0000;
const PGD_HOLDER_OFFSET: usize = 0x1_43d6_4fb8 - 0x1_4000_0000;
const DRAW_PLAN_OFFSET: usize = 0x1_40af_d940 - 0x1_4000_0000;
const DRAW_PLAN_PROLOGUE: [u8; 16] = [0x48, 0x8B, 0xC4, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D];
const SET_TIME_OFFSET: usize = 0x1_4064_4750 - 0x1_4000_0000;
const SET_TIME_PROLOGUE: [u8; 16] = [0x48, 0x89, 0x5C, 0x24, 0x10, 0x48, 0x89, 0x6C, 0x24, 0x18, 0x48, 0x89, 0x74, 0x24, 0x20, 0x57];
/// The padding between the two area getters: the file holds the address 0x14009BC97 here.
const AREA_GETTER_PAD_OFFSET: usize = 0x1_406f_38a8 - 0x1_4000_0000;
const AREA_GETTER_PAD_TARGET: usize = 0x1_4009_bc97 - 0x1_4000_0000;
const SAVE_REQUEST_OFFSET: usize = 0x1_4067_b720 - 0x1_4000_0000;
const SAVE_REQUEST_PROLOGUE: [u8; 14] = [0x40, 0x53, 0x48, 0x83, 0xEC, 0x60, 0x0F, 0xB6, 0xD9, 0xE8, 0x72, 0x31, 0x19, 0x00];
const SPIRIT_DELETE_OFFSET: usize = 0x1_404b_7080 - 0x1_4000_0000;
const SPIRIT_DELETE_PROLOGUE: [u8; 16] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xF9, 0x48, 0x8B, 0xDA];
const SESSION_MAN_OFFSET: usize = 0x1_43d8_1560 - 0x1_4000_0000;
const REPOINT_OFFSET: usize = 0x1_405f_adf0 - 0x1_4000_0000;
const REPOINT_PROLOGUE: [u8; 14] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x18, 0x89, 0x54, 0x24, 0x10];
/// `CSWorldGeomManImp`'s instance pointer and its multiplay mode byte (docs/plans/2026-12-05/03-white-walls.md; the same
/// fields wall_watch.rs reads).
const GEOM_MAN_OFFSET: usize = 0x1_43d7_0c38 - 0x1_4000_0000;
const GEOM_MODE_FIELD: usize = 0x194;
/// The multiplay mode decision's first jump ("player count is not 1 -> mode 1"), as the file holds it (03-white-walls.md):
/// its landmark starts 3 bytes before it, at 0x1406D85D7.
const WALL_JUMP_SITE: usize = 0x1_406d_85da;
const WALL_LANDMARK_AT: usize = 0x1_406d_85d7;
/// The game's `jne +9` there, and ours: `jmp +5`, straight to the Colosseum match test.
const WALL_JUMP_ORIGINAL: [u8; 2] = [0x75, 0x09];
const WALL_JUMP_PATCHED: [u8; 2] = [0xEB, 0x05];
/// The Colosseum match test that follows the two player tests (it sets mode 1 only during a quick match).
#[cfg(test)]
const WALL_ARENA_TEST: usize = 0x1_406d_85e1;
/// The test of the region-multiplay answer (0x1409FAAB0) between the two. Our jump skips it too: that predicate has its
/// own player-count arm (the count at its argument's +0x1C above 1), so keeping it would keep the walls in a session.
/// Alone it reads only the area flag, which solo_items_spells already answers 0 (review of 03, 2026-12-05).
#[cfg(test)]
const WALL_REGION_TEST: usize = 0x1_406d_85dc;

/// Personal flag groups (id / 1000): NPC gifts (400xxx), key and event items (700xxx, 710xxx, 720xxx).
const PERSONAL_GROUPS: [u32; 4] = [400, 700, 710, 720];
/// The door and fog scripts that ask "is this my world" (logs of 2026-12-02: 1 on the guest, 0 in solo).
const OWN_WORLD_EVENTS: [u32; 3] = [90_005_501, 90_005_881, 90_005_883];
/// 2026-12-03 (test 2 note 1, live switch `more_doors_own_world`): door and lever scripts that asked "is this my world"
/// on the guest after the join and got no (alone: yes), so no "Open" prompt: the Chapel doors (90005620/90005621,
/// entities 10001570/10001575; 90005632, entity 10001681) and the others seen asking in that test.
const MORE_OWN_WORLD_EVENTS: [u32; 6] = [90_005_620, 90_005_621, 90_005_632, 90_005_510, 90_005_512, 90_005_570];
/// 2026-12-03 (owner: "Nothing should be blocked because it's multiplayer"; scripts, scratchpad mp-blocks.md G1/G2,
/// live switch `guest_item_events`): common events that ask "is this my world" before an item's effect: 922 the
/// Pureblood Knight's Medal's warp (SpEffect 502160 -> Mohgwyn), 920 the SpEffect 502190 -> flag 116 step, 930 the
/// lift medallions (Dectus, Rold, Haligtree). A guest's warp goes through its own travel path (PORT item 82).
const GUEST_ITEM_EVENTS: [u32; 3] = [920, 922, 930];
/// A pickup's save waits this long (the pickup's other flags and the item land first).
const PICKUP_SAVE_DELAY: Duration = Duration::from_millis(500);

static BASE: AtomicUsize = AtomicUsize::new(0);
static LOGS: AtomicU32 = AtomicU32::new(0);
const LOG_MAX: u32 = 2000;
static SAVE_LOGS: AtomicU32 = AtomicU32::new(0);
const SAVE_LOG_MAX: u32 = 400;
static SAVE_REQUEST_OK: AtomicBool = AtomicBool::new(false);
static REPOINT_OK: AtomicBool = AtomicBool::new(false);
static PENDING_SAVE: Mutex<Option<(Instant, u32)>> = Mutex::new(None);
/// The own-save index of each personal group seen in flag world mode 0 (index into PERSONAL_GROUPS).
static OWN_INDEX: Mutex<[Option<u32>; 4]> = Mutex::new([None; 4]);
static FORCED_EVENTS: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static PASS_TIME_SEQ: AtomicU32 = AtomicU32::new(0);
static PASS_TIME_LAST: Mutex<Option<(Instant, u32, u32)>> = Mutex::new(None);
/// The two Lua calls of a closed room / bad link (resolved site, original 5 bytes), and whether they are quiet now.
static QUIET_SITES: Mutex<Vec<(usize, Vec<u8>)>> = Mutex::new(Vec::new());
static QUIET_NOW: AtomicBool = AtomicBool::new(false);
static SPIRIT_LOGS: AtomicU32 = AtomicU32::new(0);
const SPIRIT_LOG_MAX: u32 = 300;
static LAST_LOBBY: AtomicU32 = AtomicU32::new(u32::MAX);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game singletons.
    unsafe { (addr as *const T).read_volatile() }
}

fn note(text: impl FnOnce() -> String) {
    if LOGS.fetch_add(1, Ordering::Relaxed) < LOG_MAX {
        log::info!("solo_feel: {}", text());
    }
}

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

fn is_guest() -> bool {
    matches!(lobby(), Some(LobbyState::Client))
}

fn game_man() -> usize {
    peek::<usize>(BASE.load(Ordering::Relaxed) + GAME_MAN_OFFSET)
}

/// This game's world type (`GameMan+0xBCA`; 0 = its own world).
fn world_type() -> u8 {
    peek::<u8>(game_man() + 0xbca)
}

fn player_game_data() -> usize {
    peek::<usize>(peek::<usize>(BASE.load(Ordering::Relaxed) + PGD_HOLDER_OFFSET) + 8)
}

pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let _ = catch_unwind(install_patches);
    let _ = catch_unwind(install_hooks);
    let _ = catch_unwind(resolve_quiet_sites);
}

fn install_patches() {
    const XOR_EAX: &[u8] = &[0x31, 0xC0, 0x0F, 0x1F, 0x00];
    const AL_ONE: &[u8] = &[0xB0, 0x01, 0x0F, 0x1F, 0x00];
    const NOP7: &[u8] = &[0x0F, 0x1F, 0x80, 0x00, 0x00, 0x00, 0x00];
    // Flasks: the flask setup asks "multiplayer?" twice and cuts the charges to the phantom amount.
    live_patch(Live::SoloFlasks, "flask setup: charges as in solo (1)", pelite::pattern!("FF 48 8B C8 E8 37 CB EF FF 8B 4D 6F 84 C0"), 4, 0xE8, XOR_EAX);
    live_patch(Live::SoloFlasks, "flask setup: charges as in solo (2)", pelite::pattern!("FF 48 8B C8 E8 1E C9 EF FF 84 C0 75 47 83"), 4, 0xE8, XOR_EAX);
    // Cutscenes: the host marks a guest "skip cutscenes" after a boss kill or the guest's death.
    live_patch(Live::CutscenesKept, "no 'skip cutscenes' mark after a boss kill", pelite::pattern!("C6 80 EE 00 00 00 01 48 05 00 01 00 00 49"), 0, 0xC6, NOP7);
    live_patch(Live::CutscenesKept, "no 'skip cutscenes' mark after a death", pelite::pattern!("75 BB EB 07 C6 83 EE 00 00 00 01 48 8B 74"), 4, 0xC6, NOP7);
    // 2026-12-03 (the host's quit crash 0xc0000374, five crash dumps alike): at exit the game's file-device manager
    // finalizer (0x141F4CE50, registered once with the game's exit-time finalizer registry at 0x141F4D542) destroys the
    // archive devices it still owns (loop at 0x141F4A3A0, owned flag +0x38); one of them belongs to a game heap already
    // destroyed, so its free reaches the CRT allocator with garbage and the process dies. The loop now skips destroying
    // them (the jne becomes a jmp: they leak as the process ends; the rest of the cleanup runs as before).
    live_patch(Live::QuitNoCrash, "exit: the file devices still owned are left to the process end", pelite::pattern!("48 83 EB 40 80 7B 38 01 75 2F 4C 8B 73 30 4D 85 F6"), 8, 0x75, &[0xEB]);
    // Distance: the "too far from the host" warning and countdown.
    live_patch(Live::NoDistanceLimit, "no 'too far from the host' countdown", pelite::pattern!("83 78 08 00 0F 84 A0 01 00 00 48 8D 4C 24"), 4, 0x0F, &[0xE9, 0xA1, 0x01, 0x00, 0x00, 0x90]);
    // Runes: the co-op rate (the multiplier starts at 1.0), a guest's kill bonus path, a guest's boss bonus path.
    live_patch(Live::FullRunes, "runes: the solo rate", pelite::pattern!("00 48 8B C8 E8 17 6A 3A 00 84 C0 74 3E 48"), 4, 0xE8, &[0xE9, 0x28, 0x01, 0x00, 0x00, 0x0F, 0x1F, 0x40, 0x00]);
    live_patch(Live::FullRunes, "runes: kills as in solo on a guest", pelite::pattern!("83 78 0C 06 74 5A 48 8B 1D 4B CB 71 03 48"), 4, 0x74, &[0x90, 0x90]);
    live_patch(Live::FullRunes, "runes: boss as in solo on a guest", pelite::pattern!("00 48 8B C8 E8 6A 4B 46 00 0F B6 D8 48 85"), 4, 0xE8, XOR_EAX);
    // Own progress: grace lookups, Stakes of Marika, visited regions, the world map, the safe-ground position.
    live_patch(Live::OwnProgress, "nearest grace from the own list", pelite::pattern!("F3 0F 59 F6 E8 60 0A 4B 00 0F B6 C8 84 C0"), 4, 0xE8, XOR_EAX);
    live_patch(Live::OwnProgress, "grace level from the own list", pelite::pattern!("C2 0F B6 18 E8 88 10 4B 00 0F B6 C8 84 C0"), 4, 0xE8, XOR_EAX);
    live_patch(Live::OwnProgress, "Stakes of Marika (1)", pelite::pattern!("3C 02 33 ED E8 CF 1D 07 00 84 C0 74 68 48"), 4, 0xE8, AL_ONE);
    live_patch(Live::OwnProgress, "Stakes of Marika (2)", pelite::pattern!("9E 00 00 00 E8 3D 19 07 00 84 C0 74 21 48"), 4, 0xE8, AL_ONE);
    live_patch(Live::OwnProgress, "visited regions recorded", pelite::pattern!("E8 00 00 00 E8 04 F4 04 00 84 C0 74 1F 49"), 4, 0xE8, AL_ONE);
    live_patch(Live::OwnProgress, "world map markers", pelite::pattern!("0F 11 47 34 E8 C0 30 DF FF 84 C0 74 0A 66"), 4, 0xE8, AL_ONE);
    live_patch(Live::OwnProgress, "world map place list", pelite::pattern!("00 00 74 10 E8 EE 7B CB FF 84 C0 74 07 B0"), 4, 0xE8, AL_ONE);
    live_patch(Live::OwnProgress, "safe ground recorded", pelite::pattern!("00 48 8B C8 E8 D3 44 51 00 84 C0 74 04 B0"), 4, 0xE8, XOR_EAX);
    // Items and spells: the player count of the item and spell checks, the areas' multiplayer restrictions.
    live_patch(Live::SoloItemsSpells, "spells: no multiplayer refusal", pelite::pattern!("80 AB FE FF 8B 70 1C BF 01 00 00 00 48 8B"), 4, 0x8B, &[0x31, 0xF6, 0x90]);
    live_patch(Live::SoloItemsSpells, "items: no multiplayer refusal", pelite::pattern!("10 C2 FE FF 8B 40 1C 89 44 24 60 89 5C 24"), 4, 0x8B, &[0x31, 0xC0, 0x90]);
    live_patch(Live::SoloItemsSpells, "areas: no multiplayer item restriction", pelite::pattern!("02 C5 5F 00 80 79 2E 00 0F 95 C0 C3 97 BC"), 4, 0x80, &[0x31, 0xC0, 0xC3]);
    // (No patch of the area row's +0x2F getter 0x1406F38B0, removed 2026-12-04. Its landmark began inside an address
    // the loader relocates, so it never matched in a running game and the patch never applied. Static reading: the
    // getter has one caller, the predicate 0x1409FAB60, which is already true for two or more players through
    // [PMI+0x20] (the roster count), so in a session with a guest the patch could change nothing; alone it would only
    // change whether goods 150 may be used and a PlayerGameData+0xDF state-cancel / refund path, both base-game
    // behaviour. docs/PORT-2.7.2.0.md item 90.)
    // The guest's own body: no phantom level correction, behaviour scripts read "not a guest".
    live_patch(Live::GuestSoloState, "no phantom level correction on a guest", pelite::pattern!("A8 58 8D 03 83 79 0C 06 75 04 B0 01 EB 02"), 7, 0x06, &[0xFF]);
    live_patch(Live::GuestSoloState, "behaviour scripts: not a guest", pelite::pattern!("00 48 8B C8 E8 E5 78 5E 00 0F B6 F8 E9 4A"), 4, 0xE8, &[0x30, 0xC0, 0x0F, 0x1F, 0x00]);
    // 2026-12-03 (owner: "Nothing should be blocked because it's multiplayer"; static, scratchpad mp-blocks.md G3): the
    // Great Rune apply (`0x1404A7360`, per frame from `0x1403F2904`) applies a rune's effects only for a "host-like"
    // player (`0x1404C86A0`: chr types 0 and 8), so a guest's active rune did nothing. The test answers yes; a death
    // ends the rune for every player, as it does in solo (`0x14068F070`, from the death handler `0x1403FCF6E`).
    live_patch(Live::GuestGreatRunes, "Great Runes work on a guest", pelite::pattern!("48 8D 55 48 49 8B CC E8 59 7A F4 FF 48 8B C8 E8 B1 12 02 00"), 15, 0xE8, AL_ONE);
    live_patch(Live::GuestGreatRunes, "a guest's death ends its Great Rune as in solo", pelite::pattern!("E8 9B FD D5 FF 48 8B C8 E8 F3 95 E3 FF 84 C0"), 8, 0xE8, AL_ONE);
    // 2026-12-05 (owner: "It appeared to the fogwall that prevents multiplayer from exploring the map together"; static,
    // docs/plans/2026-12-05/03-white-walls.md): the co-op boundary walls are assets whose AssetEnvironmentGeometryParam
    // row has isCreateMultiPlayOnly (byte 0x102 bit 0x04, asset +0x19C). They are enabled only while the asset
    // manager's multiplay mode (CSWorldGeomManImp +0x194, copied to each block's +0x18E) is 1. Its update 0x1406D8560
    // sets the mode when the player count is not 1, the area is multiplayer, or a Colosseum match runs. The first
    // jump becomes a jump to the Colosseum test (0x1406D85E1): the mode is 1 only in a match. The landmark is unique at
    // 0x1406D85D7 and holds no relocated byte (scripts/port/check-source.cjs).
    live_patch(Live::NoMultiplayWalls, "assets: no multiplayer-only walls", pelite::pattern!("83 FD 01 75 09 40 84 FF 75 04 84 C0 74 02 B3 01 38 9E 94 01 00 00"), (WALL_JUMP_SITE - WALL_LANDMARK_AT) as isize, WALL_JUMP_ORIGINAL[0], &WALL_JUMP_PATCHED);
    geom_mode_line();
    // Read only: whether the loader relocated the address in the padding between the two area getters (why the removed
    // +0x2F landmark never matched; scripts/port/check-source.cjs now refuses a landmark or guard on such bytes).
    let base = BASE.load(Ordering::Relaxed);
    let pad = peek::<usize>(base + AREA_GETTER_PAD_OFFSET);
    log::info!(
        "solo_feel: the address in the padding at 0x1406f38a8 reads {pad:#x} with the image at {base:#x} (the file holds 0x14009bc97; relocated: {})",
        if pad == base + AREA_GETTER_PAD_TARGET { "yes" } else { "no" }
    );
    install_spirit_ashes();
}

/// Read only, once at install: the asset manager's multiplay mode (it is recomputed every update; wall_watch.rs logs
/// each change). Nothing is logged while the manager does not exist yet (the world is built after install).
fn geom_mode_line() {
    let manager = peek::<usize>(BASE.load(Ordering::Relaxed) + GEOM_MAN_OFFSET);
    // Unbudgeted (docs/plans/2026-12-06/13-session-side-fixes.md item 2): one ask at install; a budget refusal would lose
    // the line for the session.
    if manager < 0x10000 || !crate::door_watch::readable_always(manager + GEOM_MODE_FIELD, 1) {
        return;
    }
    let mode = peek::<u8>(manager + GEOM_MODE_FIELD);
    log::info!("solo_feel: the asset manager's multiplay mode reads {mode} at install (0x143D70C38 -> +0x194; it is recomputed every update)");
}

/// Where a short jump (`EB`/`7x` + rel8) at `site` lands (pure; the patch's arithmetic, checked by the tests).
#[cfg(test)]
fn short_jump_target(site: usize, bytes: [u8; 2]) -> usize {
    site.wrapping_add(2).wrapping_add_signed(isize::from(bytes[1] as i8))
}

/// Spirit ashes (owner, Q3: "both players should be able to summon and callback their spirits as normal"). The
/// summon itself reads no session (static analysis 2026-12-03); what stops it: the item check's phantom gate
/// (a white phantom may use only goods marked for it), and in multiplay the spirit's leader (whom it follows and
/// measures its range from) is the session host instead of its own player: four calls of 0x1409FA7E0 answer "solo".
/// Outside the Colosseum a spirit exists only in its owner's game (the other player does not see it).
fn install_spirit_ashes() {
    const XOR_EAX: &[u8] = &[0x31, 0xC0, 0x0F, 0x1F, 0x00];
    live_patch(Live::SpiritAshes, "items: no phantom-only gate on a guest", pelite::pattern!("00 00 00 00 0F 44 C8 89 4D D8 88 5C 24 39"), 4, 0x0F, &[0x90, 0x90, 0x90]);
    live_patch(Live::SpiritAshes, "items: no multiplayer gate (spirit ashes)", pelite::pattern!("7C 24 30 00 41 0F 45 D7 89 55 A0 EB 05 44"), 4, 0x41, &[0x90, 0x90, 0x90, 0x90]);
    live_patch(Live::SpiritAshes, "spirit: range from its own player", pelite::pattern!("00 48 8B C8 E8 5A 7D 53 00 84 C0 74 6D 45"), 4, 0xE8, XOR_EAX);
    live_patch(Live::SpiritAshes, "spirit: follows its own player", pelite::pattern!("00 48 8B C8 E8 EE 6F 53 00 84 C0 0F 84 9A"), 4, 0xE8, XOR_EAX);
    live_patch(Live::SpiritAshes, "spirit: its own player's position (riding)", pelite::pattern!("00 48 8B C8 E8 5E 6E 53 00 84 C0 0F 84 FF"), 4, 0xE8, XOR_EAX);
    live_patch(Live::SpiritAshes, "spirit: its own player's position", pelite::pattern!("00 48 8B C8 E8 B4 6C 53 00 84 C0 0F 84 AC"), 4, 0xE8, XOR_EAX);
    install_spirit_sharing();
}

/// Spirit sharing (owner 2026-12-03: "Try the spirit sharing idea too"; Seamless Co-op shows both players' spirits).
/// The game shares a spirit (create packet 0x4E, delete 0x4F, its NetChrSync authority) only in the Colosseum: five
/// calls of the arena check 0x1404B77F0 answer "yes" here (the check itself and its other nine callers, arena
/// effects and teams, stay). Both games need it: each sends its own spirits (to every member) and reads the others'.
/// The receiving game spawns the copy through the normal spawn under the owner's id (no copy if the owner is not
/// loaded); the owner's sync drives it. Known gap (static): a travel or death reload of the owner sends no delete;
/// the copy goes when the owner's character stops resolving on the other game.
fn install_spirit_sharing() {
    const YES: &[u8] = &[0xB0, 0x01, 0x0F, 0x1F, 0x00];
    live_patch(Live::SpiritSharing, "spirit sharing: synced from its owner", pelite::pattern!("D3 01 00 00 E8 3E B2 FF FF 84 C0 0F 84 DA"), 4, 0xE8, YES);
    live_patch(Live::SpiritSharing, "spirit sharing: create sent", pelite::pattern!("0C 84 19 00 E8 37 B1 FF FF 84 C0 0F 84 BF"), 4, 0xE8, YES);
    live_patch(Live::SpiritSharing, "spirit sharing: delete sent", pelite::pattern!("CB F9 04 00 E8 F6 BB FF FF 84 C0 0F 84 8F"), 4, 0xE8, YES);
    live_patch(Live::SpiritSharing, "spirit sharing: create / delete read", pelite::pattern!("43 01 00 00 E8 5D 93 FA FF 84 C0 0F 84 36"), 4, 0xE8, YES);
    live_patch(Live::SpiritSharing, "spirit sharing: dismissed when its owner dies", pelite::pattern!("AC EB FF FF E8 57 E1 FF FF 84 C0 74 1B 48"), 4, 0xE8, YES);
}

fn hook_entry(name: &str, offset: usize, prologue: &[u8], body: fn(&Registers)) {
    let site = BASE.load(Ordering::Relaxed) + offset;
    if !crate::patch::code_matches(site, prologue) {
        log::warn!("solo_feel: {name} at {site:#x} does not read as expected; not hooked");
        return;
    }
    // SAFETY: a byte-checked function entry with no relative instruction in the stolen bytes; the callback runs
    // before the original with its registers.
    let hook = unsafe {
        hook_closure_jmp_back(
            site,
            move |regs: *mut Registers| {
                // ilhook's entry registers (the closure runs inside the hook, in the unsafe block above).
                let r = &*regs;
                let _ = catch_unwind(AssertUnwindSafe(|| body(r)));
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("solo_feel: {name} hooked at {site:#x}");
        }
        Err(e) => log::warn!("solo_feel: hooking {name} failed: {e:?}"),
    }
}

fn install_hooks() {
    let base = BASE.load(Ordering::Relaxed);
    hook_entry("the load's draw plan (home restore)", DRAW_PLAN_OFFSET, &DRAW_PLAN_PROLOGUE, home_restore);
    hook_entry("the set-time request", SET_TIME_OFFSET, &SET_TIME_PROLOGUE, pass_time_request);
    // (The save entry 0x14067CC40 is hooked once, by grace_watch; its hook calls `save_entry` below.)
    hook_entry("the spirit delete read", SPIRIT_DELETE_OFFSET, &SPIRIT_DELETE_PROLOGUE, |r| spirit_log("delete read", r));
    install_menu_slot_log(base);
    SAVE_REQUEST_OK.store(crate::patch::code_matches(base + SAVE_REQUEST_OFFSET, &SAVE_REQUEST_PROLOGUE), Ordering::Relaxed);
    REPOINT_OK.store(crate::patch::code_matches(base + REPOINT_OFFSET, &REPOINT_PROLOGUE), Ordering::Relaxed);
    log::info!(
        "solo_feel: save request {}, flag group re-point {}",
        if SAVE_REQUEST_OK.load(Ordering::Relaxed) { "found" } else { "NOT found" },
        if REPOINT_OK.load(Ordering::Relaxed) { "found" } else { "NOT found" }
    );
}

/// `CreateDrawPlan` entry: back in its own world after another's (B29), the game would restore the home record
/// (HP, FP, flasks, items) and skip the full refill; the record is empty after our instant join (0 HP kills on
/// arrival). Marked as a pseudo-world return instead, the game keeps the player as it is and refills nothing.
fn home_restore(_r: &Registers) {
    let gm = game_man();
    if gm < 0x10000 || world_type() != 0 || peek::<u8>(gm + 0xb29) == 0 {
        return;
    }
    let pgd = player_game_data();
    let (hp, fp) = (peek::<i32>(pgd + 0x10), peek::<i32>(pgd + 0x1c));
    let (rec_hp, rec_fp) = (peek::<i32>(pgd + 0x110), peek::<i32>(pgd + 0x114));
    if !live(Live::HomeKeepsState) {
        note(|| format!("home: the game restores its home record (HP {rec_hp}, FP {rec_fp}; now HP {hp}, FP {fp}); switch off"));
        return;
    }
    // SAFETY: GameMan's own flag bytes (read by the getter 0x14067B460, cleared by the load right after).
    unsafe {
        ((gm + 0xb29) as *mut u8).write_volatile(0);
        ((gm + 0xb59) as *mut u8).write_volatile(1);
    }
    note(|| format!("home: kept as it left (HP {hp}, FP {fp}); the home record (HP {rec_hp}, FP {rec_fp}) not restored"));
}

/// `0x140644750(WorldAreaTime, hour, minute, second)`: a guest's request is dropped by the game (only the host owns
/// the clock); it goes to the host instead (steam.rs lobby data), and the host's game passes the time for both.
fn pass_time_request(r: &Registers) {
    let this = r.rcx as usize;
    let (h, m, s) = (r.rdx as u32, r.r8 as u32, r.r9 as u32);
    if !is_guest() || this < 0x10000 || peek::<u8>(this + 0x114) != 0 {
        return;
    }
    if !live(Live::GuestPassTime) {
        note(|| format!("pass time: the guest asked for {h:02}:{m:02}:{s:02}; switch off"));
        return;
    }
    {
        let Ok(mut last) = PASS_TIME_LAST.lock() else { return };
        if let Some((at, lh, lm)) = *last
            && (lh, lm) == (h, m)
            && at.elapsed() < Duration::from_secs(10)
        {
            return;
        }
        *last = Some((Instant::now(), h, m));
    }
    let seq = PASS_TIME_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
    if let Ok(mut out) = crate::steam::PASS_TIME_TO_PUBLISH.lock() {
        *out = Some(format!("{seq}:{h}:{m}:{s}"));
    }
    note(|| format!("pass time: the guest asked for {h:02}:{m:02}:{s:02}; sent to the host (#{seq})"));
}

/// Spirit sharing, log only: each create / delete with its arguments and, where an argument points at readable
/// memory, its u64s at +8 (the spirit's handle in a create) and +0x10 (the owner's handle).
pub(crate) fn spirit_log(what: &str, r: &Registers) {
    if SPIRIT_LOGS.fetch_add(1, Ordering::Relaxed) >= SPIRIT_LOG_MAX {
        return;
    }
    let show = |v: u64| {
        let a = v as usize;
        if crate::door_watch::readable(a, 0x18) {
            format!("{v:#x} [+8 {:#x}, +0x10 {:#x}]", peek::<u64>(a + 8), peek::<u64>(a + 0x10))
        } else {
            format!("{v:#x}")
        }
    };
    log::info!(
        "solo_feel: spirit {what} (session {:?}, world {}): rcx {}, rdx {}, r8 {}",
        lobby(),
        world_type(),
        show(r.rcx),
        show(r.rdx),
        show(r.r8)
    );
}

/// From grace_watch's hook on the save entry (one hook per site): the save log.
pub(crate) fn save_entry(regs: *mut Registers) {
    // grace_watch installs before this module: without the image base `game_man()` would read a bare offset.
    if BASE.load(Ordering::Relaxed) == 0 {
        return;
    }
    // SAFETY: ilhook's entry registers of the hooked call, read only.
    let r = unsafe { &*regs };
    let _ = catch_unwind(AssertUnwindSafe(|| save_written(r)));
}

fn save_written(r: &Registers) {
    if SAVE_LOGS.fetch_add(1, Ordering::Relaxed) >= SAVE_LOG_MAX {
        return;
    }
    let gm = game_man();
    log::info!(
        "solo_feel: save written (arg {:#x}, world {}, session {:?}, request byte {})",
        r.r8 as u8,
        world_type(),
        lobby(),
        peek::<u8>(gm + 0xb72)
    );
}

/// Instructions that make an event script something the player does with their own hands: an action button in an area
/// (3[24]: doors, levers, fog walls, pickups), an ObjAct use (5[2]: doors, lifts, chests) and the ObjAct's own state
/// (2005[5] / [6] / [14]: the script that offers or withdraws "Open").
const INTERACTION_INSTRUCTIONS: [(u32, u32); 5] = [(3, 24), (5, 2), (2005, 5), (2005, 6), (2005, 14)];
/// Instructions that hand a boss to the game that runs the script (2009[6] boss room entry, 2004[28] network update
/// authority): a script with one of these keeps the base game's answers, so the host's game stays the boss's authority
/// (the boss fog gate 9005800 is one).
const OWNER_ONLY_INSTRUCTIONS: [(u32, u32); 2] = [(2009, 6), (2004, 28)];

/// Whether a script with these instructions is the player's own interaction (see [`interactive_event`]).
fn is_interaction(ids: &[(u32, u32)]) -> bool {
    ids.iter().any(|i| INTERACTION_INSTRUCTIONS.contains(i)) && !ids.iter().any(|i| OWNER_ONLY_INSTRUCTIONS.contains(i))
}

/// Event id -> whether its script is the player's own interaction (read once per id).
static INTERACTIVE: Mutex<Option<std::collections::HashMap<u32, bool>>> = Mutex::new(None);

/// Test 3 (2026-12-04, live switch `guest_interactions`; owner: "I do not want to run into this issue in future areas of
/// the game"): the base game lets only the world's owner (the host) work doors, levers, lifts and the like: their scripts
/// end or take a "watch only" path when "is this my world" or "may this game update this map" answers no, which it
/// always does on a guest (the Stranded Graveyard door 90005500, logs 00:12:50). A per-door list (OWN_WORLD_EVENTS ...)
/// would miss every later area, so the rule is by what the script does: one that waits for this player's action button
/// or ObjAct use, or sets an ObjAct's state, gets the single-player answers on a guest, in every area.
fn interactive_event(id: u32, event: usize) -> bool {
    if let Ok(cache) = INTERACTIVE.lock()
        && let Some(known) = cache.as_ref().and_then(|m| m.get(&id))
    {
        return *known;
    }
    let Some(ids) = crate::door_watch::instruction_ids(event) else {
        return false;
    };
    let yes = is_interaction(&ids);
    if let Ok(mut cache) = INTERACTIVE.lock() {
        cache.get_or_insert_with(Default::default).insert(id, yes);
    }
    yes
}

/// Instructions that only read the world: condition groups, time / flag / area / world / character / asset tests
/// (banks 0, 1, 3, 4, 5) and the flow (waits, skips, gotos, ends, labels: banks 1000, 1001, 1003, 1004, 1005, 1014).
const READ_ONLY_BANKS: [u32; 11] = [0, 1, 3, 4, 5, 1000, 1001, 1003, 1004, 1005, 1014];
/// Instructions that only change what this game draws or plays: an asset shown or hidden (2005[3]), an asset's own
/// animation (2003[18]), effects (2006[*]), a sound (2010[2]), this event's network sync (2000[2]).
fn draws_only(i: (u32, u32)) -> bool {
    matches!(i, (2005, 3) | (2003, 18) | (2006, _) | (2010, 2) | (2000, 2))
}

/// Whether a script only reads the world and changes what is drawn, and does draw something (an asset or an effect).
fn is_drawing(ids: &[(u32, u32)]) -> bool {
    !ids.is_empty()
        && ids.iter().all(|i| READ_ONLY_BANKS.contains(&i.0) || draws_only(*i))
        && ids.iter().any(|i| matches!(i, (2005, 3) | (2006, _)))
}

/// Event id -> whether its script only draws (read once per id).
static DRAWING: Mutex<Option<std::collections::HashMap<u32, bool>>> = Mutex::new(None);

/// Test 3 (2026-12-04, live switch `guest_world_drawing`; owner: "the first door you open had a white fog wall. The
/// fog wall wasn't there when they were spectating me, but as soon as they spawned in, it appeared"): the base game
/// keeps a summon inside the host's area with white walls that map scripts draw only in another's world (the Chapel's
/// 90005621: the wall's effect stays until "my own world and the door is open"). A script that only shows or hides
/// assets and effects changes nothing in either world, so on a guest it gets the single-player answer and draws what
/// the host's game draws, in every area.
fn drawing_event(id: u32, event: usize) -> bool {
    if let Ok(cache) = DRAWING.lock()
        && let Some(known) = cache.as_ref().and_then(|m| m.get(&id))
    {
        return *known;
    }
    let Some(ids) = crate::door_watch::instruction_ids(event) else {
        return false;
    };
    let yes = is_drawing(&ids);
    if let Ok(mut cache) = DRAWING.lock() {
        cache.get_or_insert_with(Default::default).insert(id, yes);
    }
    yes
}

/// Whether a door / fog / interaction script's "is this my world" and "may this game update this map" get the solo
/// answer on this game (solo_rules.rs log_my_world, log_my_world_now, log_map_owner).
pub fn own_world_event(id: u32, event: usize) -> bool {
    if !is_guest() {
        return false;
    }
    let listed = (OWN_WORLD_EVENTS.contains(&id) && live(Live::DoorFogOwnWorld))
        || (MORE_OWN_WORLD_EVENTS.contains(&id) && live(Live::MoreDoorsOwnWorld))
        || (GUEST_ITEM_EVENTS.contains(&id) && live(Live::GuestItemEvents))
        || (live(Live::GuestInteractions) && interactive_event(id, event))
        || (live(Live::GuestWorldDrawing) && drawing_event(id, event));
    if !listed {
        return false;
    }
    let first = FORCED_EVENTS.lock().is_ok_and(|mut seen| {
        let new = !seen.contains(&id);
        if new {
            seen.push(id);
        }
        new
    });
    if first {
        note(|| format!("event {id}: 'is this my world' answered as in solo (own world) on the guest"));
        crate::door_watch::dump_event(id, event);
    }
    true
}

/// The boss fog gate's owner script (common_func 9005800; args X0 defeat flag, X4 fog asset, X8 the region inside,
/// X12 the "fog traversed" flag every boss start waits for, X16 the boss, X20 the action button; Souls Modding wiki,
/// "Intro to Elden Ring EMEVD").
const BOSS_FOG_EVENT: u32 = 9005800;
/// Its instructions this rule relies on (index, (bank, id)), from the 2.7.2.0 script (test 3 dumps): the prompt and
/// walk-through part (8, 15, 16, 22, 35) and the boss-authority part (43 goto-if-other-world, 44 boss room entry,
/// 45 network authority, 48 networked "traversed" flag, 49 end-if-other-world). Any other shape: no change.
const BOSS_FOG_SHAPE: [(usize, (u32, u32)); 10] = [
    (8, (3, 26)),
    (15, (1003, 13)),
    (16, (3, 26)),
    (22, (1003, 13)),
    (35, (3, 26)),
    (43, (1003, 13)),
    (44, (2009, 6)),
    (45, (2004, 28)),
    (48, (2003, 69)),
    (49, (1003, 14)),
];
/// The "go to the summon path" world-type gotos before the walk (15: to L3, 22: to L2 before the walk) that answer
/// "own world" on a guest; the one at 43 (to L2, skipping the boss room entry and the network authority) and the ends
/// at 49 / 52 keep the true answer.
const BOSS_FOG_OWN_GOTOS: [usize; 2] = [15, 22];
/// Whether the running 9005800 has the shape above (checked once).
static BOSS_FOG_CHECKED: Mutex<Option<bool>> = Mutex::new(None);

fn boss_fog_shape_ok(event: usize) -> bool {
    if let Ok(known) = BOSS_FOG_CHECKED.lock()
        && let Some(ok) = *known
    {
        return ok;
    }
    let Some(ids) = crate::door_watch::instruction_ids(event) else {
        return false;
    };
    let ok = BOSS_FOG_SHAPE.iter().all(|(i, want)| ids.get(*i) == Some(want));
    if let Ok(mut known) = BOSS_FOG_CHECKED.lock() {
        *known = Some(ok);
    }
    if ok {
        note(|| "boss fog 9005800: the script has the expected shape — a guest may go through first".to_string());
    } else {
        log::warn!("solo_feel: boss fog 9005800 does not have the expected instructions — guest-first stays off");
    }
    ok
}

/// Owner (2026-12-04, live switch `guest_boss_fog_first`): "Guests should also be able to go through boss fog walls
/// first if they want to. The host should be able to follow the guest into the boss fight". On a guest, 9005800 gets
/// "own world" for its prompt and its walk (the 3[26] conditions and the gotos at 15 / 22), so the guest sees
/// "Traverse" and walks through as the host would. After the walk the script asks again at 43 with the true answer
/// ("other world"), so it skips the boss room entry and the network authority (the host's game stays the boss's
/// authority) and, like a vanilla summon after the host, applies the multiplayer buffs and sets the networked
/// "traversed" flag X12, which starts the boss and reaches the host at once by the game's own flag packet (0x1A, sent
/// by any game's networked event-script set; flag_sync's map-flag message follows 20 s later). The
/// host's own 9005800 is still waiting at its prompt: the host follows the normal way and its entry takes the
/// authority then. `immediate` = a 1003 test (answered by instruction index); false = a 3[26] condition (all of them).
pub fn boss_fog_own_world(id: u32, event: usize, immediate: bool) -> bool {
    if id != BOSS_FOG_EVENT || !is_guest() || !live(Live::GuestBossFogFirst) || !boss_fog_shape_ok(event) {
        return false;
    }
    if !immediate {
        return true;
    }
    crate::door_watch::current_index(event).is_some_and(|i| BOSS_FOG_OWN_GOTOS.contains(&i))
}

/// Whether a flag lives in a personal group (never shared between games while personal_flags is on).
pub fn personal_flag(id: u32) -> bool {
    PERSONAL_GROUPS.contains(&(id / 1000)) && live(Live::PersonalFlags)
}

fn group_node(fm: usize, group: u32) -> Option<(u32, u32)> {
    crate::quest_watch::node(fm, group).map(|n| (peek::<u32>(n + 0x28), peek::<u32>(n + 0x30)))
}

/// Before a flag world mode switch: in the own world (mode 0) the personal groups' own-save indices are noted.
pub fn personal_before(fm: usize) {
    if fm < 0x10000 || peek::<u32>(fm + 0x78) != 0 {
        return;
    }
    let Ok(mut idx) = OWN_INDEX.lock() else { return };
    for (k, g) in PERSONAL_GROUPS.iter().enumerate() {
        if let Some((1, i)) = group_node(fm, *g) {
            idx[k] = Some(i);
        }
    }
}

/// After a switch into another's world (modes 1 and 3) on a guest: the personal groups point back at its own save.
pub fn personal_after(fm: usize, mode: u32) {
    if fm < 0x10000 || !matches!(mode, 1 | 3) || !is_guest() {
        return;
    }
    if !live(Live::PersonalFlags) || !REPOINT_OK.load(Ordering::Relaxed) {
        return;
    }
    let known = OWN_INDEX.lock().map(|i| *i).unwrap_or([None; 4]);
    let blocks = peek::<u32>(fm + 0x24);
    let base = BASE.load(Ordering::Relaxed);
    // SAFETY: the game's own re-point call `void(flagman, group, own index)` (the one the mode switch uses for
    // groups 6-8 and 60-89), byte-checked at install.
    let repoint: extern "win64" fn(u64, u64, u64) = unsafe { std::mem::transmute(base + REPOINT_OFFSET) };
    let mut done = Vec::new();
    for (k, g) in PERSONAL_GROUPS.iter().enumerate() {
        let before = group_node(fm, *g);
        if matches!(before, Some((1, _)) | None) {
            done.push(format!("{g}: {before:?} kept"));
            continue;
        }
        let index = known[k].unwrap_or(40 + g / 10);
        if index >= blocks {
            done.push(format!("{g}: index {index} >= {blocks}, kept"));
            continue;
        }
        repoint(fm as u64, u64::from(*g), u64::from(index));
        done.push(format!("{g}: {before:?} -> {:?}", group_node(fm, *g)));
    }
    note(|| format!("personal flags (mode {mode}): {}", done.join(", ")));
}

/// An item-lot flag turned on: the game is asked for a save shortly after (its 60 s limit skipped).
pub fn pickup_taken(id: u32) {
    if !live(Live::PickupSaves) || !SAVE_REQUEST_OK.load(Ordering::Relaxed) {
        return;
    }
    if let Ok(mut p) = PENDING_SAVE.lock() {
        *p = Some((Instant::now() + PICKUP_SAVE_DELAY, id));
    }
}

fn resolve_quiet_sites() {
    let sites = [
        ("room closed message", pelite::pattern!("85 C9 74 05 E8 83 B8 8D FF 49 8B CE E8 AB")),
        ("bad link message", pelite::pattern!("85 C9 74 05 E8 8E AF 8D FF 49 8B CE E8 76")),
    ];
    let Ok(mut list) = QUIET_SITES.lock() else { return };
    for (name, pat) in sites {
        if let Some(site) = crate::patch::resolve_landmark(name, pat, 4, 0xE8) {
            // SAFETY: a landmark-checked .text site, read only.
            let orig: Vec<u8> = (0..5).map(|i| unsafe { site.add(i).read_volatile() }).collect();
            list.push((site as usize, orig));
        }
    }
    log::info!("solo_feel: {} of 2 session message calls found", list.len());
}

/// Every frame on the game thread.
pub fn tick() {
    let _ = catch_unwind(log_session_slot);
    let _ = catch_unwind(pending_save);
    let _ = catch_unwind(host_pass_time);
    let _ = catch_unwind(quiet_session_messages);
    let _ = catch_unwind(guest_spells);
    crate::spirit_share::tick();
}

/// `CSPlayerMenuCtrl` vtable slot +0x68 `0x1407C2700(this) -> bool` (static, scratchpad mp-blocks.md G7; 16 bytes, no
/// relative instruction; `this` is not read): "no" for a guest or while joining, and for a host with guests. Which menu
/// entry it greys out is not known, so it is only logged (once per caller and answer, in a session) for the next test.
const MENU_SLOT_OFFSET: usize = 0x1_407c_2700 - 0x1_4000_0000;
const MENU_SLOT_PROLOGUE: [u8; 16] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x30, 0x33, 0xDB, 0x89, 0x5C, 0x24, 0x20];
static MENU_SLOT_SEEN: Mutex<Vec<(usize, u8)>> = Mutex::new(Vec::new());

fn install_menu_slot_log(base: usize) {
    let site = base + MENU_SLOT_OFFSET;
    if !crate::patch::code_matches(site, &MENU_SLOT_PROLOGUE) {
        log::warn!("solo_feel: the menu slot check at {site:#x} moved; not logged");
        return;
    }
    // SAFETY: a byte-checked function entry; the body calls the original with its one register argument.
    match unsafe { ilhook::x64::hook_closure_retn(site, menu_slot_check, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("solo_feel: menu slot check hooked at {site:#x} (log only)");
        }
        Err(e) => log::error!("solo_feel: hooking the menu slot check failed: {e:?}"),
    }
}

fn menu_slot_check(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    // SAFETY: ilhook's trampoline of `bool(this)`.
    let f: extern "win64" fn(u64) -> u64 = unsafe { std::mem::transmute(ori) };
    let ret = f(r.rcx);
    let _ = catch_unwind(|| {
        if !matches!(lobby(), Some(LobbyState::Host | LobbyState::Client)) {
            return;
        }
        let base = BASE.load(Ordering::Relaxed);
        let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(base) } else { 0 };
        let answer = ret as u8;
        let new = MENU_SLOT_SEEN.try_lock().is_ok_and(|mut seen| {
            let new = seen.len() < 40 && !seen.contains(&(caller, answer));
            if new {
                seen.push((caller, answer));
            }
            new
        });
        if new {
            log::info!("solo_feel: menu slot check (CSPlayerMenuCtrl +0x68) from rva {caller:#x} answered {answer} in a session ({:?})", lobby());
        }
    });
    ret as usize
}

static SPELLS_DONE: AtomicBool = AtomicBool::new(false);

/// 2026-12-03 (scratchpad mp-blocks.md G6, live switch `guest_spells`): a co-op player may cast a spell only if its
/// MagicParam row has the phantom flag (`enable_white`, checked by `0x140D41510` from CanUseMagic at `0x140690B58`).
/// Once the params are loaded, every row a player may cast (`enable_live`) gets the phantom flag too, so a guest casts
/// what it casts at home. In memory only (the regulation file is untouched); off at start, nothing is changed.
fn guest_spells() {
    if SPELLS_DONE.load(Ordering::Relaxed) || !live(Live::GuestSpells) {
        return;
    }
    let changed = crate::sdk::with_instance_mut::<eldenring::cs::SoloParamRepository, _>(|repo| {
        let index = <eldenring::cs::Magic as eldenring::cs::SoloParam>::INDEX as usize;
        repo.solo_param_holders.get(index).and_then(|h| h.get_res_cap(0))?;
        let ids: Vec<u32> =
            repo.rows::<eldenring::cs::Magic>().filter(|(_, r)| r.enable_live() && !r.enable_white()).map(|(id, _)| id).collect();
        for id in &ids {
            if let Some(row) = repo.get_mut::<eldenring::cs::Magic>(*id) {
                row.set_enable_white(true);
            }
        }
        Some(ids.len())
    })
    .flatten();
    if let Some(n) = changed {
        SPELLS_DONE.store(true, Ordering::Relaxed);
        note(|| format!("spells: {n} spells a player may cast were not castable by a guest; now they are"));
    }
}

/// Once per session state change: this game's net slot (`SessionManager+0x230`; spirit handles are numbered by it,
/// so two games on the same slot would collide).
fn log_session_slot() {
    let state = lobby().map_or(0, |l| l as u32);
    if LAST_LOBBY.swap(state, Ordering::Relaxed) == state {
        return;
    }
    let sm = peek::<usize>(BASE.load(Ordering::Relaxed) + SESSION_MAN_OFFSET);
    note(|| format!("session state {:?}: net slot {}", lobby(), peek::<u32>(sm + 0x230)));
}

fn pending_save() {
    let due = {
        let Ok(mut p) = PENDING_SAVE.lock() else { return };
        match *p {
            Some((at, id)) if Instant::now() >= at => {
                *p = None;
                Some(id)
            }
            _ => None,
        }
    };
    let Some(id) = due else { return };
    if world_type() != 0 {
        note(|| format!("pickup {id}: no save (in another's world; its own save keeps its own pickups)"));
        return;
    }
    let gm = game_man();
    let before = peek::<u8>(gm + 0xb72);
    // SAFETY: the game's save request `bool(u8 respect_interval)`, byte-checked at install; 0 skips the 60 s check.
    let request: extern "win64" fn(u64) -> u64 = unsafe { std::mem::transmute(BASE.load(Ordering::Relaxed) + SAVE_REQUEST_OFFSET) };
    let ret = request(0);
    let after = peek::<u8>(gm + 0xb72);
    note(|| format!("pickup {id}: save requested (answer {}, request byte {before} -> {after})", ret as u8));
}

fn host_pass_time() {
    if !matches!(lobby(), Some(LobbyState::Host)) || !live(Live::GuestPassTime) {
        return;
    }
    let wanted: Vec<(u32, u32, u32)> = match crate::steam::PASS_TIME_FROM_GUESTS.lock() {
        Ok(mut q) if !q.is_empty() => q.drain(..).collect(),
        _ => return,
    };
    if let Some(&(h, m, s)) = wanted.last() {
        let done = crate::sdk::with_instance_mut::<WorldAreaTime, _>(|t| t.request_time(h % 24, m % 60, s % 60)).is_some();
        note(|| format!("pass time: a guest asked for {h:02}:{m:02}:{s:02}; {}", if done { "passed on this game" } else { "no clock yet" }));
    }
}

/// While the mod keeps a session the game would have left, the game's own "room closed" and "bad connection"
/// messages are kept quiet (they still fired: survey 2026-12-02).
fn quiet_session_messages() {
    let want = crate::stay_connected::armed() && live(Live::QuietKeptSession);
    if QUIET_NOW.load(Ordering::Relaxed) == want {
        return;
    }
    let Ok(list) = QUIET_SITES.lock() else { return };
    for (site, orig) in list.iter() {
        let bytes: &[u8] = if want { &[0x31, 0xC0, 0x0F, 0x1F, 0x00] } else { orig };
        // SAFETY: a landmark-checked 5-byte call in .text, written on the game thread that runs it.
        if let Err(e) = unsafe { crate::patch::apply(*site as *mut u8, bytes) } {
            log::warn!("solo_feel: session message call at {site:#x}: {e:?}");
        }
    }
    QUIET_NOW.store(want, Ordering::Relaxed);
    log::info!("solo_feel: session messages {}", if want { "quiet (the mod keeps the session)" } else { "as the game does" });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 03-white-walls.md: our short jump at 0x1406D85DA lands on the Colosseum match test, skipping both player tests;
    /// the game's `jne` lands on "mode 1". The site is 3 bytes into the landmark, on the byte live_patch expects.
    #[test]
    fn the_wall_patch_lands_on_the_colosseum_test() {
        assert_eq!(short_jump_target(WALL_JUMP_SITE, WALL_JUMP_PATCHED), WALL_ARENA_TEST);
        assert_eq!(short_jump_target(0x1_406d_85da, [0xEB, 0x05]), 0x1_406d_85e1);
        assert_eq!(short_jump_target(WALL_JUMP_SITE, WALL_JUMP_ORIGINAL), 0x1_406d_85e5);
        assert_eq!(WALL_JUMP_SITE - WALL_LANDMARK_AT, 3);
        assert_eq!(WALL_JUMP_PATCHED[0], 0xEB);
        assert_eq!(WALL_JUMP_ORIGINAL[0], 0x75);
        // The region test sits between the site and our landing, so it is skipped as well (see WALL_REGION_TEST).
        assert_eq!(WALL_JUMP_SITE + WALL_JUMP_PATCHED.len(), WALL_REGION_TEST);
        assert!(WALL_REGION_TEST < short_jump_target(WALL_JUMP_SITE, WALL_JUMP_PATCHED));
        // A backward short jump decodes as one too.
        assert_eq!(short_jump_target(0x1000, [0xEB, 0xFE]), 0x1000);
    }

    #[test]
    fn a_script_the_player_works_by_hand_is_the_guests_own() {
        // The Stranded Graveyard door (90005500 waits for the ObjAct use), its drawing script (90005501 sets the ObjAct
        // state), the Chapel door (90005620: an action button): the guest's own.
        assert!(is_interaction(&[(1003, 205), (5, 2), (2003, 69)]));
        assert!(is_interaction(&[(1003, 12), (2003, 66), (5, 10), (2005, 6), (1000, 4)]));
        assert!(is_interaction(&[(2000, 2), (3, 26), (3, 24), (0, 0), (2007, 10)]));
        // The boss fog gate (9005800: an action button, then boss room entry and network authority): the host's.
        assert!(!is_interaction(&[(3, 26), (3, 24), (2009, 6), (2004, 28), (2003, 69)]));
        // A script with no interaction at all (an enemy's or the map's setup): left alone.
        assert!(!is_interaction(&[(1003, 14), (2003, 66), (2004, 1)]));
        assert!(!is_interaction(&[]));
    }

    #[test]
    fn a_script_that_only_draws_a_wall_is_the_guests_own() {
        // The Chapel's white wall 90005621 (test 3 dump): hide the asset or show the wall's effect until "own world and
        // the door flag", then remove it.
        let wall = [
            (1003, 101), (2005, 3), (1000, 4), (1014, 0), (2006, 4), (3, 26),
            (3, 0), (0, 0), (2006, 5), (2010, 2), (1001, 0), (2005, 3),
        ];
        assert!(is_drawing(&wall));
        // A door script that also sets a flag (90005501), the boss fog (9005800), nothing drawn: not.
        assert!(!is_drawing(&[(1003, 12), (2003, 66), (5, 10), (2003, 18), (2005, 6), (1000, 4)]));
        assert!(!is_drawing(&[(3, 26), (3, 24), (2004, 14), (2009, 6), (2004, 28), (2003, 69)]));
        assert!(!is_drawing(&[(1003, 14), (3, 0), (1001, 0)]));
        assert!(!is_drawing(&[]));
    }

    #[test]
    fn the_boss_fog_script_has_the_shape_guest_first_relies_on() {
        // 9005800 as the game ran it in test 3 (door_watch dump, 2026-12-04): 63 instructions.
        let ids: [(u32, u32); 63] = [
        (1003,101), (1001,1), (1000,108), (1003,101), (1000,10), (3,2), (3,0), (0,0), (3,26), (0,0), (3,0), (0,0),
        (1003,2), (1000,103), (1014,0), (1003,13), (3,26), (3,0), (3,24), (3,0), (0,0), (0,0), (1003,13), (1003,2),
        (2010,11), (1004,0), (2004,14), (1000,3), (2004,14), (1014,3), (1003,101), (1,0), (3,2), (0,0), (0,0),
        (3,26), (3,0), (0,0), (3,0), (0,0), (1003,2), (1000,8), (1014,1), (1003,13), (2009,6), (2004,28), (1014,2),
        (2009,4), (2003,69), (1003,14), (1000,4), (1014,10), (1003,14), (3,26), (3,0), (3,6), (3,6), (0,0), (3,24),
        (0,0), (2004,14), (2009,8), (1000,4),
        ];
        assert!(BOSS_FOG_SHAPE.iter().all(|(i, want)| ids.get(*i) == Some(want)));
        // The gotos answered "own world" come before the walk; the one before the boss room entry keeps the truth.
        assert!(BOSS_FOG_OWN_GOTOS.iter().all(|i| ids[*i] == (1003, 13) && *i < 24));
        assert_eq!(ids[24], (2010, 11)); // the fog sound, right before the walk
        assert!(!BOSS_FOG_OWN_GOTOS.contains(&43));
    }
}
