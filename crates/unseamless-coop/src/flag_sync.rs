//! Fork (2026-12-01): shared progress through the game's event flags (owner's rules, see
//! docs/PORT-2.7.2.0.md item 23). Static analysis of 2.7.2.0:
//!
//! - every gameplay flag change goes through `0x1405D3410(flagman = [0x143D6F4D8], &id, state, &tag,
//!   log, _)`; `tag` (`r9`) is `{u8 kind, .., +8 data}`: 1 = a C string naming the caller, 2 = an
//!   EMEVD event, 3 = talk ESD, 6 = an ObjAct (chests, doors, levers). Save load and game init bypass it.
//! - graces: BonfireWarpParam `eventflagId`; bosses: GameAreaParam `defeatBossFlagId`; loot:
//!   ItemLotParam `getItemFlagId` (and the pickup path's return address).
//! - flags of 10 digits belong to map blocks and, on a guest in the host's world, live in a per-world
//!   set; flags under 10 digits (graces) are the save's own.
//!
//! Synced both ways (whoever does it first): graces (with a notice), ObjAct states (a chest's OPEN state
//! — its loot is a different flag and stays per player — doors, levers), boss kills, character deaths
//! (NPCs), items an NPC's talk script gives (the other player gets the same item lot), and (run 33,
//! 2026-12-02) every flag a talk script sets: an NPC conversation's quest steps (Melina's offer set
//! 4698 / 9000 / 9020 / 4651-4653 on the host only). Logged only: EMEVD flags (many are set again on
//! every arrival). Never synced: loot pickups,
//! flags the game itself synced, clears. A guest writes the flags of the host's world that belong to its own world
//! (story steps, map-block states, see [`keep_for_own_world`]) into its own world at the moment they change, with the
//! game's own home-world setter ([`home_write`]); a crash or quit in the session loses nothing.
//!
//! World changes (2026-12-03, docs/WORLD-CHANGES-PLAN.md, live switch `world_changes`; owner: "It should apply them to
//! the guest world when it happens like the host", no backup file): the host's burning of the Erdtree, the Ashen change
//! and the Sealing Tree reach a guest's own world as they happen; a grace the host's event script turns off is turned
//! off on a settled guest and in its own save (kind 29); a grace lit in a session whose map's era does not match the
//! guest's own world (Farum Azula: 110, Ashen Leyndell: 300, Enir-Ilim: 330, old Leyndell 71100-71110: 300 off) is kept
//! out of its own save (lit again there if a later change brings the era); after a world change a guest goes home
//! through a load, never in place. `pending-world-flags.txt` of older builds is written in the next home load (after
//! `0x1405D0610` returns to `0x140AF4910`, before the map's event scripts start) and removed.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use eldenring::cs::{
    BonfireWarpParam, CSSessionManager, GameAreaParam, GameDataMan, ItemLotParam_enemy, ItemLotParam_map, LobbyState,
    ShopLineupParam, ShopLineupParam_Recipe, SoloParamRepository,
};
use ilhook::x64::{CallbackOption, HookFlags, Registers, hook_closure_retn};
use unseamless_core::protocol::progress_kind;

mod handins;
mod npc_steps;

const SET_FLAG_OFFSET: usize = 0x1_405d_3410 - 0x1_4000_0000;
const SET_FLAG_PROLOGUE: [u8; 15] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x48, 0x89, 0x74, 0x24, 0x18, 0x57, 0x48, 0x83, 0xEC, 0x30];
const GET_FLAG_OFFSET: usize = 0x1_405f_a700 - 0x1_4000_0000;
const GET_FLAG_PROLOGUE: [u8; 12] = [0x44, 0x8B, 0x41, 0x1C, 0x44, 0x8B, 0xDA, 0x33, 0xD2, 0x41, 0x8B, 0xC3];
const FLAG_MAN_OFFSET: usize = 0x1_43d6_f4d8 - 0x1_4000_0000;
const PLACE_NAME_OFFSET: usize = 0x1_40d1_3990 - 0x1_4000_0000;
const PLACE_NAME_PROLOGUE: [u8; 12] = [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x8B, 0xDA];
const MSG_REPO_OFFSET: usize = 0x1_43d8_4588 - 0x1_4000_0000;
const AWARD_LOT_OFFSET: usize = 0x1_4056_4170 - 0x1_4000_0000;
const AWARD_LOT_PROLOGUE: [u8; 12] = [0x40, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57];
const MAP_ITEM_MAN_OFFSET: usize = 0x1_43d6_eae0 - 0x1_4000_0000;
const GAME_MAN_OFFSET: usize = 0x1_43d7_09a8 - 0x1_4000_0000;

// Return addresses (rva) of the setter's callers.
const RET_ITEM_PICKUP: usize = 0x56_4488;
const RET_CHR_DEAD: usize = 0x3F_D09A;
const RET_NET_RECEIVED: [usize; 4] = [0x5D_3876, 0xC9_CC0A, 0xC9_CD1D, 0x5C_EBEF];
/// The talk script's give-item command (talk command 104) calling `0x14055DC70` -> `0x140564170`.
const RET_TALK_GIVE_ITEM: usize = 0xEA_A689;
/// EMEVD AwardItemLot (2003[4]/[36]).
const RET_EMEVD_AWARD: usize = 0x56_DFED;

/// The direct item give `0x1405EBC80(category, id, quantity)` (no item lot): talk command 52 and the
/// EMEVD direct gives (2003:43, 2003:24) call it. Melina's Torrent whistle came this way (run 33).
const GIVE_ITEM_OFFSET: usize = 0x1_405e_bc80 - 0x1_4000_0000;
const GIVE_ITEM_PROLOGUE: [u8; 18] =
    [0x40, 0x56, 0x57, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x50, 0x48, 0xC7, 0x44, 0x24, 0x30, 0xFE, 0xFF, 0xFF, 0xFF];
/// Its callers (return rva): talk command 52 (an NPC's conversation), EMEVD 2003:43 / 2003:24.
const RET_TALK_GIVE_DIRECT: usize = 0xEA_9CF5;
const RET_EMEVD_GIVE_DIRECT: [usize; 2] = [0x56_E09B, 0x56_DF6B];
/// `Progress` kind: this player got a remembrance (`id` = the reward lot's `getItemFlagId`).
const KIND_REMEMBRANCE: u8 = 15;

fn remembrance_ledger() -> Option<std::path::PathBuf> {
    Some(crate::logger::active_log_dir()?.parent()?.join("remembrances.txt"))
}

/// Whether this player already got the remembrance of `flag`. Its lot's flag says so, except for a
/// guest in the host's world and a map-block (10-digit) flag, which lives in the host's world there: a
/// per-character ledger (`unseamless-coop/remembrances.txt`) decides then.
fn has_remembrance(flag: u32) -> bool {
    if world_type() != 0 && flag >= 1_000_000_000 {
        let key = format!("{}|{flag}", own_name());
        return remembrance_ledger().and_then(|p| std::fs::read_to_string(p).ok()).is_some_and(|t| t.lines().any(|l| l.trim() == key));
    }
    flag_value(flag) == Some(true)
}

fn note_remembrance(flag: u32) {
    use std::io::Write;
    if let Some(path) = remembrance_ledger()
        && let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path)
    {
        let _ = writeln!(f, "{}|{flag}", own_name());
    }
}

fn boss_defeated() {
    crate::boss_rules::BOSS_DEFEATS.fetch_add(1, Ordering::Relaxed);
}

/// `Progress` kind: an NPC's conversation gave this item directly (`id` = item id, `who` =
/// "name|category|quantity").
const KIND_GIFT_ITEM: u8 = 13;

/// Kinds beyond the protocol's grace kind (same numbering space, see `progress_kind`).
const KIND_OBJECT: u8 = 2;
const KIND_BOSS: u8 = 3;
const KIND_DEATH: u8 = 4;
const KIND_GIFT: u8 = 5;
/// A story / quest flag turned on (talk scripts, and event scripts under 10 digits); 6 = travel.rs,
/// 7 unused.
const KIND_STORY: u8 = 8;
/// The same, turned off (an NPC's quest state moving on clears the old state).
const KIND_STORY_OFF: u8 = 9;
/// A map block's event-script flag that stayed on for [`WORLD_SETTLE`] (a lift, a bridge, an NPC moved).
const KIND_WORLD: u8 = 10;
/// A grace the host's event script turned off (Ashen Capital: Leyndell's graces 71100-71110), docs/WORLD-CHANGES-PLAN.md
/// fix 2: turned off on a guest that has settled in that world, in its own save too.
const KIND_GRACE_OFF: u8 = 29;

/// When a flag from each other game was last applied here (travel: a host's trip that follows its own flag changes may
/// be one this game's copy of the same script also makes).
static LAST_APPLIED: Mutex<Option<HashMap<u64, std::time::Instant>>> = Mutex::new(None);

/// How long ago a flag from `from` was last applied here (`None`: never).
pub(crate) fn since_flag_from(from: u64) -> Option<std::time::Duration> {
    LAST_APPLIED.lock().ok().and_then(|m| m.as_ref().and_then(|m| m.get(&from).map(|t| t.elapsed())))
}

/// How long a map block's event-script flag must stay on before it is shared.
const WORLD_SETTLE: std::time::Duration = std::time::Duration::from_secs(20);

/// Flags the run logs (runs 32-33) saw an event script turn on more than once in one session: state
/// that is set again on every load or fight, not progress. More are learned live (see [`note_on`]) and
/// kept in `unseamless-coop/transient-flags.txt`.
const TRANSIENT_SEED: [u32; 58] = [
    3626, 4160, 4320, 10009614, 16009464, 1041353702, 1041372340, 1041383731, 1041383750, 1041383760, 1041383761,
    1041383762, 1041383763, 1042363740, 1042363741, 1042363742, 1042363743, 1042363744, 1042363745, 1042363746,
    1042363747, 1042372610, 1042372701, 1042373700, 1042373701, 1042373702, 1042373703, 1042375000, 1042375003,
    1042375005, 1042382290, 1042382300, 1042382719, 1042385002, 1043363700, 1043363701, 1043363702, 1043363704,
    1043372340, 1043372732, 1043373701, 1043373703, 1043373705, 1043373707, 1043373710, 1043373722, 1043373726,
    1043373731, 1043373733, 1043373734, 1043383700, 1043383703, 1044332240, 1044362300, 1099002980, 1242335065,
    1244365016, 1244365021,
];

#[derive(Default)]
struct Learned {
    loaded: bool,
    transient: HashSet<u32>,
    /// How many times each flag turned on this run.
    ons: HashMap<u32, u32>,
    /// Map block flags waiting to settle: id -> when it turned on.
    settling: HashMap<u32, std::time::Instant>,
}
static LEARNED: Mutex<Option<Learned>> = Mutex::new(None);

/// Event scripts set a burst of flags from this game's own save as an area loads; those are setup,
/// not progress (and a save that is behind would push old quest states onto the other player). Event
/// flags this soon after this game's player came (back) into the world are not shared.
const LOAD_SETTLE: std::time::Duration = std::time::Duration::from_secs(10);
/// When this game's player last became active (None while not active).
static ACTIVE_SINCE: Mutex<Option<std::time::Instant>> = Mutex::new(None);

fn track_load() {
    let active = crate::sdk::with_instance::<eldenring::cs::WorldChrMan, _>(|w| {
        w.main_player.as_ref().is_some_and(|p| fromsoftware_shared::Subclass::superclass(&**p).chr_flags1c8.is_active())
    })
    .unwrap_or(false);
    if let Ok(mut since) = ACTIVE_SINCE.lock() {
        match (active, since.is_some()) {
            (true, false) => *since = Some(std::time::Instant::now()),
            (false, true) => *since = None,
            _ => {}
        }
    }
}

/// A world reset (an instant join's or a rest's) or a flag world mode switch re-runs the event scripts' setup like a
/// load does: the burst of flags that follows is setup, not progress, so the settle window starts again (2026-12-02
/// two-PC runs: after each instant join the guest reported 151 story / quest flags and 65 map flags from that burst,
/// the host applied them, and the guest wrote them into its own world back home).
pub fn world_reset_now() {
    if let Ok(mut since) = ACTIVE_SINCE.lock()
        && since.is_some()
    {
        *since = Some(std::time::Instant::now());
    }
}

/// A flag another game shares is not applied here while this game's own scripts (or the game's own network sync)
/// changed it this recently: they are driving it (2026-12-02: a door's flags, applied 20 s late on both games after
/// the door script had moved on, left the door unusable for both players).
const LOCAL_HOLD: std::time::Duration = std::time::Duration::from_secs(90);

#[derive(Default)]
struct LocalChanges {
    /// Last state change made in this game (its scripts or the game's sync), by flag id.
    at: HashMap<u32, std::time::Instant>,
    /// Flags the game's own network sync has written here this run: it shares them itself, so this module does not.
    net_synced: HashSet<u32>,
    /// Flags whose last change here was the game's own network sync (not this game's scripts).
    last_by_net: HashSet<u32>,
}

static LOCAL_CHANGES: Mutex<Option<LocalChanges>> = Mutex::new(None);

fn note_local_change(id: u32, net_synced: bool) {
    if let Ok(mut guard) = LOCAL_CHANGES.lock() {
        let l = guard.get_or_insert_with(LocalChanges::default);
        l.at.insert(id, std::time::Instant::now());
        if net_synced {
            l.net_synced.insert(id);
            l.last_by_net.insert(id);
        } else {
            l.last_by_net.remove(&id);
        }
    }
}

fn changed_here_lately(id: u32) -> bool {
    LOCAL_CHANGES
        .lock()
        .ok()
        .and_then(|g| g.as_ref().and_then(|l| l.at.get(&id).map(|t| t.elapsed() < LOCAL_HOLD)))
        .unwrap_or(false)
}

/// Whether this game's own scripts (not the game's network sync) changed a flag in the last [`LOCAL_HOLD`] (npc_steps.rs:
/// the game's sync writes a host's NPC step on a guest just before our step message about it arrives).
fn scripts_changed_lately(id: u32) -> bool {
    changed_here_lately(id)
        && !LOCAL_CHANGES.lock().ok().and_then(|g| g.as_ref().map(|l| l.last_by_net.contains(&id))).unwrap_or(false)
}

fn game_syncs(id: u32) -> bool {
    LOCAL_CHANGES.lock().ok().and_then(|g| g.as_ref().map(|l| l.net_synced.contains(&id))).unwrap_or(false)
}

/// Whether this game's player has been in the world for [`LOAD_SETTLE`].
fn settled_in_world() -> bool {
    ACTIVE_SINCE.lock().ok().and_then(|s| *s).is_some_and(|t| t.elapsed() >= LOAD_SETTLE)
}

fn transient_file() -> Option<std::path::PathBuf> {
    Some(crate::logger::active_log_dir()?.parent()?.join("transient-flags.txt"))
}

fn with_learned<R>(f: impl FnOnce(&mut Learned) -> R) -> Option<R> {
    let mut guard = LEARNED.lock().ok()?;
    let l = guard.get_or_insert_with(Learned::default);
    if !l.loaded {
        l.loaded = true;
        l.transient.extend(TRANSIENT_SEED);
        if let Some(text) = transient_file().and_then(|p| std::fs::read_to_string(p).ok()) {
            l.transient.extend(text.lines().filter_map(|v| v.trim().parse::<u32>().ok()));
        }
    }
    Some(f(l))
}

/// A flag turned on in this game: counts it; the second time in a run it becomes transient (kept in the
/// file). Returns whether the flag is transient.
fn note_on(id: u32) -> bool {
    with_learned(|l| {
        let n = l.ons.entry(id).or_insert(0);
        *n += 1;
        if *n >= 2 && l.transient.insert(id) {
            log::info!("flag_sync: flag {id} turned on again this run — treated as temporary state from now on");
            if let Some(path) = transient_file() {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                    let _ = writeln!(f, "{id}");
                }
            }
            l.settling.remove(&id);
        }
        l.transient.contains(&id)
    })
    .unwrap_or(true)
}

fn is_transient(id: u32) -> bool {
    with_learned(|l| l.transient.contains(&id)).unwrap_or(true)
}

/// A story / quest flag this game may share: set by a talk script, or by an event script under 10
/// digits; not a per-player flag (merchant stock and Bell Bearings: ShopLineupParam), not temporary.
fn story_flag(id: u32, class: Class) -> bool {
    // Run 34: 8-digit flags (3201xxxx and the like) are dungeon map-block flags, shared like the 10-digit
    // ones (world_flags), not as story; story is 7 digits or fewer.
    let by_script = class == Class::Talk || (class == Class::Emevd && id < 10_000_000 && settled_in_world());
    by_script
        && crate::solo_rules::live_story_flags()
        && !with_tables(|t| t.per_player.contains(&id)).unwrap_or(true)
        && !is_transient(id)
        // NPC gifts, key and event items (400/700/710/720xxx) stay each player's own (solo_feel.rs personal flags).
        && !crate::solo_feel::personal_flag(id)
}

static BASE: AtomicUsize = AtomicUsize::new(0);
static ARMED: AtomicBool = AtomicBool::new(false);
/// Set while this module writes a flag itself (so its own writes are not reported back).
static APPLYING: AtomicBool = AtomicBool::new(false);
static FLAG_LOGS: AtomicU32 = AtomicU32::new(0);
static HELD_BACK: AtomicU32 = AtomicU32::new(0);
const FLAG_LOG_MAX: u32 = 20_000;

#[derive(Default)]
struct Tables {
    /// Grace event flag -> place name text id.
    graces: HashMap<u32, i32>,
    bosses: HashSet<u32>,
    loot: HashSet<u32>,
    /// Per-player flags by the owner's rules: merchant stock and Bell Bearings (ShopLineupParam and its
    /// recipe table: stock and release flags).
    per_player: HashSet<u32>,
    /// Boss reward lots: their `getItemFlagId` -> the lot (a lot holding a remembrance: EquipParamGoods
    /// `goodsType` [`GOODS_TYPE_REMEMBRANCE`]).
    remembrances: HashMap<u32, u32>,
    /// A unique map treasure's `getItemFlagId` -> its base lot (the lowest row id holding that flag); lots of crafting
    /// materials only (`goodsType` 2, respawning gatherables) are left out.
    treasures: HashMap<u32, u32>,
    /// Every lot (map and enemy) -> its `getItemFlagId` (0 rows left out).
    lot_flags: HashMap<u32, u32>,
}
/// EquipParamGoods `goodsType` of a remembrance (community param docs; confirmed by the start-up log).
const GOODS_TYPE_REMEMBRANCE: u8 = 3;
/// EquipParamGoods `goodsType` of a crafting material (community param docs).
const GOODS_TYPE_CRAFTING: u8 = 2;
/// ItemLotParam `lotItemCategory` of goods.
const LOT_CATEGORY_GOODS: i32 = 1;
static TABLES: Mutex<Option<Tables>> = Mutex::new(None);

fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < 0x10000 {
        return T::default();
    }
    // SAFETY: callers pass fields of live game objects.
    unsafe { (addr as *const T).read_volatile() }
}

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // SAFETY: reads of the mapped image's .text at charted function entries.
    (0..expected.len()).all(|i| unsafe { ((site + i) as *const u8).read_volatile() } == expected[i])
}

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

fn in_session() -> bool {
    matches!(lobby(), Some(LobbyState::Host | LobbyState::Client))
}

/// This game's world type (`GameMan+0xBCA`; 0 = its own world).
fn world_type() -> u8 {
    let base = BASE.load(Ordering::Relaxed);
    peek::<u8>(peek::<usize>(base + GAME_MAN_OFFSET) + 0xbca)
}

/// This game's character name.
pub(crate) fn own_name() -> String {
    crate::sdk::with_instance::<GameDataMan, _>(|g| {
        let name = &g.main_player_game_data.character_name;
        let len = name.iter().position(|c| *c == 0).unwrap_or(name.len());
        String::from_utf16_lossy(&name[..len])
    })
    .filter(|n| !n.is_empty())
    .unwrap_or_else(|| "Your partner".to_string())
}

macro_rules! lot_items {
    ($name:ident, $ty:ty) => {
        fn $name(row: &$ty) -> [(i32, i32); 8] {
            [
                (row.lot_item_id01(), row.lot_item_category01()),
                (row.lot_item_id02(), row.lot_item_category02()),
                (row.lot_item_id03(), row.lot_item_category03()),
                (row.lot_item_id04(), row.lot_item_category04()),
                (row.lot_item_id05(), row.lot_item_category05()),
                (row.lot_item_id06(), row.lot_item_category06()),
                (row.lot_item_id07(), row.lot_item_category07()),
                (row.lot_item_id08(), row.lot_item_category08()),
            ]
        }
    };
}
lot_items!(lot_items_map, <ItemLotParam_map as eldenring::cs::SoloParam>::StructType);
lot_items!(lot_items_enemy, <ItemLotParam_enemy as eldenring::cs::SoloParam>::StructType);

/// Build the param-driven flag tables once the params are loaded.
fn with_tables<R>(f: impl FnOnce(&Tables) -> R) -> Option<R> {
    let mut guard = TABLES.try_lock().ok()?;
    if guard.is_none() {
        let built = crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
            let mut t = Tables::default();
            for (_, row) in repo.rows::<BonfireWarpParam>() {
                if row.eventflag_id() != 0 {
                    t.graces.insert(row.eventflag_id(), row.text_id1());
                }
            }
            for (_, row) in repo.rows::<GameAreaParam>() {
                if row.defeat_boss_flag_id() != 0 {
                    t.bosses.insert(row.defeat_boss_flag_id());
                }
            }
            let mut examples = Vec::new();
            let mut remembrance = |lot: u32, flag: u32, items: [(i32, i32); 8], t: &mut Tables| {
                let found = items.iter().find(|(id, cat)| {
                    *cat == LOT_CATEGORY_GOODS
                        && *id > 0
                        && repo.get::<eldenring::cs::EquipParamGoods>(*id as u32).is_some_and(|g| g.goods_type() == GOODS_TYPE_REMEMBRANCE)
                });
                if let Some((goods, _)) = found
                    && flag != 0
                {
                    t.remembrances.insert(flag, lot);
                    if examples.len() < 6 {
                        examples.push(format!("lot {lot} goods {goods} flag {flag}"));
                    }
                }
            };
            let crafting_only = |items: &[(i32, i32); 8]| {
                let real: Vec<_> = items.iter().filter(|(id, _)| *id > 0).collect();
                !real.is_empty()
                    && real.iter().all(|(id, cat)| {
                        *cat == LOT_CATEGORY_GOODS
                            && repo.get::<eldenring::cs::EquipParamGoods>(*id as u32).is_some_and(|g| g.goods_type() == GOODS_TYPE_CRAFTING)
                    })
            };
            for (lot, row) in repo.rows::<ItemLotParam_map>() {
                let flag = row.get_item_flag_id();
                t.loot.insert(flag);
                let items = lot_items_map(row);
                remembrance(lot, flag, items, &mut t);
                if flag != 0 {
                    t.lot_flags.insert(lot, flag);
                    if !crafting_only(&items) {
                        let base = t.treasures.entry(flag).or_insert(lot);
                        *base = (*base).min(lot);
                    }
                }
            }
            for (lot, row) in repo.rows::<ItemLotParam_enemy>() {
                let flag = row.get_item_flag_id();
                t.loot.insert(flag);
                remembrance(lot, flag, lot_items_enemy(row), &mut t);
                if flag != 0 {
                    t.lot_flags.insert(lot, flag);
                }
            }
            log::info!("flag_sync: {} unique map treasures (flagged lots, crafting materials left out)", t.treasures.len());
            log::info!("flag_sync: {} remembrance lots found (e.g. {})", t.remembrances.len(), examples.join("; "));
            t.loot.remove(&0);
            for (_, row) in repo.rows::<ShopLineupParam>() {
                t.per_player.insert(row.event_flag_for_stock());
                t.per_player.insert(row.event_flag_for_release());
            }
            for (_, row) in repo.rows::<ShopLineupParam_Recipe>() {
                t.per_player.insert(row.event_flag_for_stock());
                t.per_player.insert(row.event_flag_for_release());
            }
            t.per_player.remove(&0);
            t
        })?;
        if built.graces.is_empty() {
            return None;
        }
        log::info!(
            "flag_sync: tables ready — {} graces, {} boss flags, {} loot flags, {} per-player shop flags",
            built.graces.len(),
            built.bosses.len(),
            built.loot.len(),
            built.per_player.len()
        );
        *guard = Some(built);
    }
    guard.as_ref().map(f)
}

/// Install the hooks (boot, with `gameplay.solo_rules`).
pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let hooks = [
        ("event flag setter", base + SET_FLAG_OFFSET, &SET_FLAG_PROLOGUE[..], gate_set_flag as fn(*mut Registers, usize) -> usize),
        ("item lot award", base + AWARD_LOT_OFFSET, &AWARD_LOT_PROLOGUE[..], gate_award_lot),
    ];
    let mut ok = true;
    for (name, site, prologue, body) in hooks {
        if !code_reads(site, prologue) {
            log::warn!("flag_sync: {name} at {site:#x} moved; flag sync off");
            ok = false;
            continue;
        }
        // SAFETY: a byte-verified function entry; the body forwards to the original.
        match unsafe { hook_closure_retn(site, body, CallbackOption::None, HookFlags::empty()) } {
            Ok(h) => {
                std::mem::forget(h);
                log::info!("flag_sync: {name} hooked at {site:#x}");
            }
            Err(e) => {
                log::error!("flag_sync: hooking {name} failed: {e:?}");
                ok = false;
            }
        }
    }
    ARMED.store(ok, Ordering::Relaxed);
    if ok {
        install_home_write(base);
        npc_steps::install(base);
    }
    // The guest's drop filter: separate as well.
    let site = base + LOT_FILTER_OFFSET;
    if code_reads(site, &LOT_FILTER_PROLOGUE) {
        // SAFETY: a byte-verified function entry; the body forwards to the original.
        match unsafe { hook_closure_retn(site, gate_lot_filter, CallbackOption::None, HookFlags::empty()) } {
            Ok(h) => {
                std::mem::forget(h);
                log::info!("flag_sync: item-lot filter hooked at {site:#x} (a guest's drops roll as a single player's)");
            }
            Err(e) => log::error!("flag_sync: hooking the item-lot filter failed: {e:?}"),
        }
    } else {
        log::warn!("flag_sync: item-lot filter at {site:#x} moved; a guest's drops stay the game's");
    }
    // The direct item give: separate, so a mismatch here leaves the rest of flag sync on.
    let site = base + GIVE_ITEM_OFFSET;
    if !code_reads(site, &GIVE_ITEM_PROLOGUE) {
        log::warn!("flag_sync: direct item give at {site:#x} moved; NPC item copies off");
        return;
    }
    // SAFETY: a byte-verified function entry; the body forwards to the original.
    match unsafe { hook_closure_retn(site, gate_give_item, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            GIVE_HOOKED.store(true, Ordering::Relaxed);
            log::info!("flag_sync: direct item give hooked at {site:#x}");
            handins::install(base);
        }
        Err(e) => log::error!("flag_sync: hooking the direct item give failed: {e:?}"),
    }
}

static GIVE_HOOKED: AtomicBool = AtomicBool::new(false);

/// After the original: an item an NPC's conversation gave directly is copied to the other players.
/// Event-script gives are logged only (each game runs those scripts itself; a copy could double them).
fn gate_give_item(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if APPLYING.load(Ordering::Relaxed) {
            return;
        }
        let base = BASE.load(Ordering::Relaxed);
        let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(base) } else { 0 };
        let (category, id, qty) = (r.rcx as i32, r.rdx as i32, r.r8 as i32);
        // A hand-in (solo play too: its NPC is learned; in a session the others at this step hand theirs in).
        if caller == RET_TALK_GIVE_DIRECT && qty < 0 {
            handins::handed_in(category, id, -qty);
        }
        if !in_session() || !crate::solo_rules::live_flag_sync() {
            return;
        }
        // Talk command 52 also TAKES items (a hand-in: quantity < 0, the same call); only a gift is copied (2026-12-03:
        // a hand-in was sent as a gift of 1, so the partner gained the item the host handed in).
        if caller == RET_TALK_GIVE_DIRECT && qty <= 0 {
            log::info!("flag_sync: an NPC's conversation took item {id} (category {category}, x{}) from this player (a hand-in; not copied)", -qty);
        } else if caller == RET_TALK_GIVE_DIRECT && crate::solo_rules::live_npc_item_gifts() {
            log::info!("flag_sync: an NPC's conversation gave item {id} (category {category}, x{qty}) — sending a copy");
            crate::progress::report(KIND_GIFT_ITEM, id as u32, format!("{}|{category}|{qty}", own_name()));
        } else if FLAG_LOGS.fetch_add(1, Ordering::Relaxed) < FLAG_LOG_MAX {
            let from = if RET_EMEVD_GIVE_DIRECT.contains(&caller) { "an event script" } else { "another caller" };
            log::info!("flag: item {id} (category {category}, x{qty}) given directly by {from} (rva {caller:#x}; not shared)");
        }
    }));
    ret as usize
}

/// Give this game's player an item directly (the game's own give, tagged as ours).
fn give_item(category: i32, id: i32, qty: i32) {
    let base = BASE.load(Ordering::Relaxed);
    if !GIVE_HOOKED.load(Ordering::Relaxed) || base == 0 {
        return;
    }
    APPLYING.store(true, Ordering::Relaxed);
    // SAFETY: the byte-checked direct give (category, id, quantity), on the game thread, as talk command
    // 52 calls it; hooked, so it reaches the original through our hook.
    unsafe {
        std::mem::transmute::<usize, extern "win64" fn(i32, i32, i32)>(base + GIVE_ITEM_OFFSET)(category, id, qty)
    };
    APPLYING.store(false, Ordering::Relaxed);
}

fn call_original(r: &Registers, ori: usize) -> u64 {
    // The setter takes two stack arguments ([rsp+0x28], [rsp+0x30] at entry): forward them too.
    let (a5, a6) = if r.rsp != 0 {
        (peek::<u64>(r.rsp as usize + 0x28), peek::<u64>(r.rsp as usize + 0x30))
    } else {
        (0, 0)
    };
    // SAFETY: `ori` is ilhook's trampoline; extra arguments are inert for shorter signatures.
    let f: extern "win64" fn(u64, u64, u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    f(r.rcx, r.rdx, r.r8, r.r9, a5, a6)
}

/// The flag's raw value (0/1), or None.
fn flag_value(id: u32) -> Option<bool> {
    let base = BASE.load(Ordering::Relaxed);
    let man = peek::<usize>(base + FLAG_MAN_OFFSET);
    let get = base + GET_FLAG_OFFSET;
    if man < 0x10000 || !code_reads(get, &GET_FLAG_PROLOGUE) {
        return None;
    }
    // SAFETY: byte-checked getter (rcx = flagman, edx = id) -> int.
    Some(unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, u32) -> i32>(get)(man, id) } != 0)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    Grace,
    Object,
    Boss,
    Death,
    Loot,
    NetSynced,
    Emevd,
    Talk,
    Other,
}

fn classify(id: u32, kind: u8, ret: usize) -> Class {
    if RET_NET_RECEIVED.contains(&ret) {
        return Class::NetSynced;
    }
    if ret == RET_ITEM_PICKUP {
        return Class::Loot;
    }
    let tables = with_tables(|t| (t.graces.contains_key(&id), t.bosses.contains(&id), t.loot.contains(&id)));
    match tables {
        Some((true, _, _)) => return Class::Grace,
        Some((_, true, _)) => return Class::Boss,
        Some((_, _, true)) => return Class::Loot,
        _ => {}
    }
    if kind == 6 {
        return Class::Object;
    }
    if ret == RET_CHR_DEAD {
        return Class::Death;
    }
    match kind {
        2 => Class::Emevd,
        3 => Class::Talk,
        _ => Class::Other,
    }
}

fn gate_set_flag(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let armed = ARMED.load(Ordering::Relaxed) && !APPLYING.load(Ordering::Relaxed);
    let before = if armed {
        catch_unwind(|| {
            let id = peek::<u32>(r.rdx as usize);
            (id, flag_value(id))
        })
        .ok()
    } else {
        None
    };
    if armed && !HOME_WRITING.load(Ordering::Relaxed) {
        let _ = catch_unwind(AssertUnwindSafe(|| npc_steps::see_call(r)));
    }
    let ret = call_original(r, ori);
    if let Some((id, Some(old))) = before {
        if r.r8 as u8 != 0 && !old {
            let _ = catch_unwind(AssertUnwindSafe(|| handins::flag_on(id, r.r9 as usize)));
        }
        let _ = catch_unwind(AssertUnwindSafe(|| after_set(r, id, old)));
        if (r.r8 as u8 != 0) != old && !in_session() {
            let _ = catch_unwind(AssertUnwindSafe(|| note_item_flag_outside(r, id, r.r8 as u8 != 0)));
        }
        // A pickup (an item-lot flag turning on, any session state) is saved at once (solo_feel.rs).
        if r.r8 as u8 != 0 && !old && with_tables(|t| t.loot.contains(&id)) == Some(true) {
            crate::solo_feel::pickup_taken(id);
        }
    }
    // Every item-lot flag this character takes goes into its ledger (solo play too; items_both.rs), and on a guest in
    // another's world into its own world's queue (the flag lives in that world's set there).
    // (Not for our own write into the own world: home_write's setter runs this hook nested.)
    let home = HOME_WRITING.load(Ordering::Relaxed);
    if ARMED.load(Ordering::Relaxed) && !home && r.r8 as u8 == 0 {
        let _ = catch_unwind(AssertUnwindSafe(|| crate::grace_map::mirror(peek::<u32>(r.rdx as usize), false)));
    }
    if ARMED.load(Ordering::Relaxed) && !home && r.r8 as u8 != 0 {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let id = peek::<u32>(r.rdx as usize);
            crate::grace_map::mirror(id, true);
            // A grace lit on this guest in another's world is in its own save at once (the grace groups are its own
            // there); its era is checked on the next frame, outside the game's setter (docs/WORLD-CHANGES-PLAN.md fix 3).
            if world_type() != 0
                && in_session()
                && is_grace(id)
                && crate::solo_rules::live_world_changes()
                && let Ok(mut p) = ERA_PENDING.lock()
            {
                p.push(id);
            }
            if id != 0 && with_tables(|t| t.loot.contains(&id)) == Some(true) {
                crate::items_both::note_taken(id);
                if keep_for_own_world(id) && in_session() {
                    home_write(id, true);
                }
            }
        }));
    }
    ret as usize
}

/// 2026-12-02 (rig run, build 13): the Stranded Graveyard pickup (Tarnished's Furled Finger + Finger Severer, flags
/// 60220 / 60310) lay on the host's ground again although the host took it in the last session and still holds both
/// items. `after_set` logs only in a session, so an item-lot flag turned off at the title, a load or the save would
/// never show. Log only: every item-lot flag change outside a session, with its caller.
static ITEM_FLAG_LOGS: AtomicU32 = AtomicU32::new(0);
const ITEM_FLAG_LOG_MAX: u32 = 2000;

fn note_item_flag_outside(r: &Registers, id: u32, state: bool) {
    if id == 0 || with_tables(|t| t.loot.contains(&id)) != Some(true) {
        return;
    }
    if ITEM_FLAG_LOGS.fetch_add(1, Ordering::Relaxed) >= ITEM_FLAG_LOG_MAX {
        return;
    }
    let base = BASE.load(Ordering::Relaxed);
    let tag = r.r9 as usize;
    let kind = peek::<u8>(tag);
    let ret = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(base) } else { 0 };
    let name = if kind == 1 { c_string(peek::<usize>(tag + 8)) } else { String::new() };
    let on = if state { "on" } else { "off" };
    log::info!("flag_sync: item flag {id} {on} outside a session — tag kind {kind} {name} caller rva {ret:#x} world {}", world_type());
}

fn after_set(r: &Registers, id: u32, old: bool) {
    let state = r.r8 as u8 != 0;
    if id == 0 || state == old || !in_session() || !crate::solo_rules::live_flag_sync() {
        return;
    }
    let base = BASE.load(Ordering::Relaxed);
    let tag = r.r9 as usize;
    let kind = peek::<u8>(tag);
    let ret_va = if r.rsp != 0 { peek::<usize>(r.rsp as usize) } else { 0 };
    let ret = ret_va.wrapping_sub(base);
    let class = classify(id, kind, ret);
    note_local_change(id, class == Class::NetSynced);
    if FLAG_LOGS.fetch_add(1, Ordering::Relaxed) < FLAG_LOG_MAX {
        let name = if kind == 1 { c_string(peek::<usize>(tag + 8)) } else { String::new() };
        let on = if state { "on" } else { "off" };
        log::info!("flag: {id} {on} [{class:?}] tag kind {kind} {name} caller rva {ret:#x} world {}", world_type());
    }
    // An ending / next-journey request (20-24, 30): never shared as a flag; ending.rs holds it and tells the others.
    if crate::ending::is_request(id) {
        return;
    }
    if guest_story_choice(id) {
        // Its own world gets it (the same gates as below); the host's world never does.
        if keep_for_own_world(id) && settled_in_world() {
            home_write(id, state);
        }
        let n = CHOICES_KEPT.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 100 {
            log::info!("flag_sync: story flag {id} {} on this guest stays its own — not sent to the host", if state { "on" } else { "off" });
        }
        return;
    }
    if !state {
        // A grace the world owner's event script turns off (a world change done together, fix 2).
        if class == Class::Grace && kind == 2 && world_type() == 0 && settled_in_world() && crate::solo_rules::live_world_changes() {
            log::info!("flag_sync: an event script turned grace {id} off in this world — the guests turn it off too");
            crate::progress::report(KIND_GRACE_OFF, id, own_name());
            return;
        }
        // Only story / quest flags are shared off as well (an NPC's old quest state cleared). With NPC steps (npc_steps.rs)
        // an off waits up to two frames for the "on" of its step; a map block's off is shared only inside a step.
        let story = story_flag(id, class);
        let map = class == Class::Emevd
            && id >= 10_000_000
            && settled_in_world()
            && crate::solo_rules::live_world_flags()
            && !is_transient(id);
        if (story || map) && npc_steps::hold_off(id, ret, story, keep_for_own_world(id) && settled_in_world()) {
            return;
        }
        if story {
            crate::progress::report(KIND_STORY_OFF, id, own_name());
            if keep_for_own_world(id) && settled_in_world() {
                home_write(id, false);
            }
        }
        return;
    }
    // A remembrance (its reward lot's flag, set when the lot is given): the other player gets their own.
    if crate::solo_rules::live_boss_rules() && let Some(lot) = with_tables(|t| t.remembrances.get(&id).copied()).flatten() {
        log::info!("flag_sync: this player got the remembrance of lot {lot} (flag {id}) — the other players get theirs");
        note_remembrance(id);
        crate::progress::report(KIND_REMEMBRANCE, id, own_name());
    }
    let transient = matches!(class, Class::Emevd | Class::Talk) && note_on(id);
    let sync_kind = match class {
        Class::Grace => progress_kind::GRACE,
        // A door or lever only once this player has settled in the world: an instant join (no load) runs the
        // world's start-up events, which set every door's start state; shared, they shut the host's open doors
        // (2026-12-02 two-PC run: the door would not open on either game).
        Class::Object if settled_in_world() => KIND_OBJECT,
        Class::Object => return,
        Class::Boss => {
            boss_defeated();
            KIND_BOSS
        }
        Class::Death => KIND_DEATH,
        _ if !transient && story_flag(id, class) => {
            // Part of a step (offs of its group this frame or the last): sent whole at the frame's end.
            let home = settled_in_world() && (keep_for_own_world(id) || (3_100..5_000).contains(&id));
            if npc_steps::step_on(id, false, home) {
                return;
            }
            KIND_STORY
        }
        Class::Emevd if !transient && settled_in_world() && crate::solo_rules::live_world_flags() => {
            // A map block's event flag: shared only once it has stayed on (see world_flags_tick); a step it makes waits
            // with it.
            npc_steps::step_on(id, true, false);
            let _ = with_learned(|l| l.settling.insert(id, std::time::Instant::now()));
            return;
        }
        _ => return,
    };
    crate::progress::report(sync_kind, id, own_name());
    // A guest's own world-state change in the host's world: written into its own world too, at once — but not the
    // start-up burst of a join (2026-12-02: 150 of 159 flags written home were that burst, and the guest died on
    // arriving).
    if keep_for_own_world(id) && settled_in_world() {
        home_write(id, true);
    }
}

/// The main story's flags (group 0, ids 0-999: the Frenzied Flame 108/109, Melina 111/112, Ranni 114, the world
/// changes 110/300/330, the ending requests) travel host -> guest only (risk P4, docs/PLAYTHROUGH-RISKS.md; owner
/// 2026-12-03 "do your fix"). The NPC quests' own choices (Ranni, Dung Eater, Volcano Manor: blocks 3100-4999) are
/// held by the same-step rule. A guest that sets one in the host's world (a choice it made there) keeps it for its
/// own world.
fn guest_story_choice(id: u32) -> bool {
    id < 1_000 && world_type() != 0 && crate::solo_rules::live_story_choices()
}

/// A host never takes a main-story flag from a guest (an older guest build may still send one).
fn host_refuses_story(kind: u8, id: u32, lobby: Option<LobbyState>) -> bool {
    matches!(kind, KIND_STORY | KIND_STORY_OFF) && id < 1_000 && lobby == Some(LobbyState::Host) && crate::solo_rules::live_story_choices()
}

static CHOICES_KEPT: AtomicU32 = AtomicU32::new(0);

/// Whether a flag set while this game is in another's world lives only in that world's flag set, so it must be
/// written into this game's own world too ([`home_write`]). Static analysis of 2.7.2.0 (docs/PORT-2.7.2.0.md items 54, 65): the flag
/// store divides an id by 1000 into a group; flag world mode 1 (a guest in a Remote world, `0x1405D20C0` ->
/// `0x1405D1AF0`) points groups 0-5, 9, 90..99 and the map-block flags (8- and 10-digit ids) at per-world buffers
/// (flagman+0x158, dropped at home), but sets groups 6-8 and 60..89 (every site-of-grace flag) back to the guest's
/// own save, which a write then reaches directly. (Item 54 queued 60,000-89,999 too, on a wrong reading; harmless.)
///
/// The same reading (graces-map research) puts the story groups 0-5 and 9 (ids 0-5,999 and 9,000-9,999) in the
/// per-world set too: story steps made in a session never reached the guest's own save. They are queued now, except
/// the NPC quest blocks 3,100-4,999 (owner's rule 3: shared only at the same step, docs/PORT-2.7.2.0.md item 64) and
/// the ending / next-journey requests (ending.rs).
fn keep_for_own_world(id: u32) -> bool {
    let story = (id < 6_000 && !(3_100..5_000).contains(&id) && !crate::ending::is_request(id)) || (9_000..10_000).contains(&id);
    world_type() != 0 && (id >= 10_000_000 || (90_000..100_000).contains(&id) || story)
}

fn c_string(p: usize) -> String {
    if p < 0x10000 {
        return String::new();
    }
    let mut out = Vec::new();
    for i in 0..96 {
        let b = peek::<u8>(p + i);
        if b == 0 {
            break;
        }
        out.push(b);
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `0x140564170(MapItemMan, lot, 4, 2)`: after the original, a talk script's gift is reported.
fn gate_award_lot(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let lot = r.rdx as u32;
    if !APPLYING.load(Ordering::Relaxed)
        && crate::solo_rules::live_items_both()
        && catch_unwind(|| crate::items_both::award_is_double(lot)).unwrap_or(false)
    {
        return 0;
    }
    let bypass = catch_unwind(ghost_bypass).unwrap_or(None);
    let ret = call_original(r, ori);
    if let Some((type_at, own)) = bypass {
        // SAFETY: the same live PlayerGameData field read and cleared just before the call (game thread).
        unsafe { (type_at as *mut i32).write_volatile(own) };
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if APPLYING.load(Ordering::Relaxed) || !in_session() || !crate::solo_rules::live_flag_sync() {
            return;
        }
        let base = BASE.load(Ordering::Relaxed);
        let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(base) } else { 0 };
        if caller == RET_TALK_GIVE_ITEM {
            log::info!("flag_sync: an NPC gave item lot {lot} — sending a copy to the other players");
            crate::progress::report(KIND_GIFT, lot, own_name());
        } else if caller == RET_EMEVD_AWARD {
            if FLAG_LOGS.fetch_add(1, Ordering::Relaxed) < FLAG_LOG_MAX {
                log::info!("flag: item lot {lot} awarded by an event script");
            }
            if crate::solo_rules::live_items_both() {
                crate::items_both::event_lot_awarded(lot);
            }
        }
    }));
    ret as usize
}

/// The item-lot filter `0x140D3F660(lot row, &chr type) -> bool` (static, scratchpad mp-blocks.md G4; 19 bytes, no
/// relative instruction): for a co-op chr type (`0x1404C8700`) a row rolls only with ItemLotParam
/// `canExecByFriendlyGhost` (+0x95 bit 0), so on a guest enemy drops and treasure spawns (the rolls from
/// `0x140555FE0` / `0x140556A90`, chr type PlayerGameData+0x98) rolled nothing. Callers pass this player's type.
const LOT_FILTER_OFFSET: usize = 0x1_40d3_f660 - 0x1_4000_0000;
const LOT_FILTER_PROLOGUE: [u8; 19] =
    [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0xD9, 0x48, 0x8B, 0xFA, 0x48, 0x8B, 0xCA];
static LOT_FILTER_LOGS: AtomicU32 = AtomicU32::new(0);

/// On a guest in another's world (live switch `guest_drops`; owner 2026-12-03: "Nothing should be blocked because it's
/// multiplayer"): the filter is asked for a single player's type, so the guest's own drops roll as at home. Its own
/// rolls only: each game rolls its own player's drops, nothing is sent.
fn gate_lot_filter(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let solo = catch_unwind(|| {
        crate::solo_rules::live_guest_drops()
            && lobby() == Some(LobbyState::Client)
            && world_type() != 0
            && r.rdx as usize >= 0x10000
            && peek::<i32>(r.rdx as usize) != 0
    })
    .unwrap_or(false);
    let own_type = 0i32;
    let rdx = if solo { &own_type as *const i32 as u64 } else { r.rdx };
    // SAFETY: ilhook's trampoline of the byte-checked filter `bool(row, &chr type)`; `own_type` outlives the call.
    let f: extern "win64" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    let ret = f(r.rcx, rdx);
    if solo && LOT_FILTER_LOGS.fetch_add(1, Ordering::Relaxed) < 20 {
        log::info!("flag_sync: a lot roll on this guest asked as a single player's (chr type {} -> 0): {}", peek::<i32>(r.rdx as usize), ret as u8);
    }
    ret as usize
}

static GHOST_BYPASSES: AtomicU32 = AtomicU32::new(0);

/// Static analysis of 2.7.2.0 (docs/PORT-2.7.2.0.md item 62): every lot roll reads this player's chr type
/// (PlayerGameData+0x98 via `0x14025F590`) and, for a co-op type, gives only rows with ItemLotParam
/// `canExecByFriendlyGhost` (+0x95 bit 0) — so a white-phantom guest got nothing from boss rewards, NPC gifts or the
/// fork's copies. For one award on a guest in another's world the type reads 0 (restored right after the call; nothing
/// else reads it in between, on the game thread). Returns (field address, own value).
fn ghost_bypass() -> Option<(usize, i32)> {
    if lobby() != Some(LobbyState::Client) || world_type() == 0 {
        return None;
    }
    let pgd = crate::sdk::with_instance::<GameDataMan, _>(|g| g.main_player_game_data.as_ptr() as usize)?;
    if pgd < 0x10000 {
        return None;
    }
    let at = pgd + 0x98;
    let own = peek::<i32>(at);
    if own == 0 {
        return None;
    }
    // SAFETY: the live PlayerGameData's chr-type field (i32), on the game thread, restored after the award.
    unsafe { (at as *mut i32).write_volatile(0) };
    let n = GHOST_BYPASSES.fetch_add(1, Ordering::Relaxed) + 1;
    if n <= 50 {
        log::info!("flag_sync: an item award on this guest rolls as a single player (chr type {own} -> 0 for the call) #{n}");
    }
    Some((at, own))
}

/// The game's own value of an event flag (other modules).
pub(crate) fn read_flag(id: u32) -> Option<bool> {
    flag_value(id)
}

/// Write an event flag with the game's setter, not reported to the other games (other modules).
pub(crate) fn write_flag(id: u32, on: bool) -> bool {
    set_flag_to(id, on)
}

/// Every site-of-grace flag (BonfireWarpParam `eventflagId`).
pub(crate) fn grace_flags() -> Vec<u32> {
    with_tables(|t| t.graces.keys().copied().collect()).unwrap_or_default()
}

/// Whether a site-of-grace flag (BonfireWarpParam eventflagId).
pub(crate) fn is_grace(id: u32) -> bool {
    id != 0 && with_tables(|t| t.graces.contains_key(&id)) == Some(true)
}

/// A unique map treasure's base lot, by its flag.
pub(crate) fn treasure_lot(flag: u32) -> Option<u32> {
    with_tables(|t| t.treasures.get(&flag).copied()).flatten()
}

/// Every unique map treasure's flag (the own-world ledger seed).
pub(crate) fn treasure_flags() -> Vec<u32> {
    with_tables(|t| t.treasures.keys().copied().collect()).unwrap_or_default()
}

/// A lot's `getItemFlagId` (0 / unknown: None).
pub(crate) fn lot_flag(lot: u32) -> Option<u32> {
    with_tables(|t| t.lot_flags.get(&lot).copied()).flatten()
}

/// Whether a lot holds a remembrance (copied by its own rule).
pub(crate) fn remembrance_lot(lot: u32) -> bool {
    with_tables(|t| t.remembrances.values().any(|&l| l == lot)).unwrap_or(false)
}

/// Award an item lot to this game's player (other modules).
pub(crate) fn give_lot(lot: u32) {
    award_lot(lot);
}

/// Write a flag into this game's own world now (a guest in another's world; other modules).
pub(crate) fn keep_for_home(id: u32) {
    if world_type() != 0 {
        home_write(id, true);
    }
}

/// On-screen notice (other modules).
pub(crate) fn show_notice(text: String) {
    notice(text);
}

/// This game's world type (`GameMan+0xBCA`; 0 = its own world), for other modules.
pub(crate) fn this_world_type() -> u8 {
    world_type()
}

/// Write a flag into this game (the game's own setter, tagged as ours).
fn set_flag(id: u32) -> bool {
    set_flag_to(id, true)
}

/// Write a flag on or off in this game (the game's own setter, tagged as ours).
fn set_flag_to(id: u32, on: bool) -> bool {
    let base = BASE.load(Ordering::Relaxed);
    let man = peek::<usize>(base + FLAG_MAN_OFFSET);
    let set = base + SET_FLAG_OFFSET;
    if man < 0x10000 || !ARMED.load(Ordering::Relaxed) {
        return false;
    }
    static NAME: &[u8] = b"unseamless-coop::flag_sync\0";
    #[repr(C)]
    struct Tag {
        kind: u8,
        pad: [u8; 7],
        name: *const u8,
    }
    let tag = Tag { kind: 1, pad: [0; 7], name: NAME.as_ptr() };
    let id_slot = id;
    APPLYING.store(true, Ordering::Relaxed);
    // SAFETY: the game's flag setter (hooked: our hook forwards to the original), on the game thread,
    // with the same argument shapes its callers use (rcx flagman, rdx &id, r8b state, r9 &tag, log, 0).
    unsafe {
        std::mem::transmute::<usize, extern "win64" fn(usize, *const u32, u8, *const Tag, u8, u8)>(set)(
            man, &id_slot, u8::from(on), &tag, 1, 0,
        );
    }
    APPLYING.store(false, Ordering::Relaxed);
    true
}

pub(crate) fn place_name(text_id: i32) -> Option<String> {
    let base = BASE.load(Ordering::Relaxed);
    let repo = peek::<usize>(base + MSG_REPO_OFFSET);
    let f = base + PLACE_NAME_OFFSET;
    if repo < 0x10000 || !code_reads(f, &PLACE_NAME_PROLOGUE) {
        return None;
    }
    // SAFETY: byte-checked lookup (rcx = MsgRepository, edx = text id) -> UTF-16 pointer or null.
    let p = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, i32) -> *const u16>(f)(repo, text_id) } as usize;
    if p < 0x10000 {
        return None;
    }
    let mut out = Vec::new();
    for i in 0..128 {
        let c = peek::<u16>(p + i * 2);
        if c == 0 {
            break;
        }
        out.push(c);
    }
    Some(String::from_utf16_lossy(&out))
}

fn award_lot(lot: u32) {
    let base = BASE.load(Ordering::Relaxed);
    let man = peek::<usize>(base + MAP_ITEM_MAN_OFFSET);
    let f = base + AWARD_LOT_OFFSET;
    if man < 0x10000 || !ARMED.load(Ordering::Relaxed) {
        return;
    }
    APPLYING.store(true, Ordering::Relaxed);
    // SAFETY: the item-lot award the talk script's give-item command makes (rcx MapItemMan, edx lot,
    // r8d 4, r9d 2), on the game thread; hooked, so it reaches the original through our hook.
    unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, u32, u32, u32)>(f)(man, lot, 4, 2) };
    APPLYING.store(false, Ordering::Relaxed);
}

/// An item-copy notice: none with live switch `quiet_items` (test 1, owner: no "received this item" message; the
/// game's own item popup is enough).
fn item_notice(text: String) {
    if crate::solo_rules::live_quiet_items() {
        log::info!("flag_sync: (quiet) {text}");
        return;
    }
    notice(text);
}

/// A notice in the same on-screen style as the join message (the game's co-op message queue).
fn notice(text: String) {
    log::info!("flag_sync: {text}");
    crate::coop_messages::show(&text);
}

/// Per frame on the game thread: apply what the other games reported, and the own-world queue.
pub fn tick() {
    if !ARMED.load(Ordering::Relaxed) {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        npc_steps::tick();
        handins::tick();
        let events = crate::progress::take_received();
        let lobby = lobby();
        for e in events {
            apply(&e, lobby);
        }
        own_world_tick(lobby);
        era_tick();
        track_load();
        world_flags_tick();
    }));
}

/// Map block event flags that stayed on for [`WORLD_SETTLE`] (and never turned on twice) are shared.
fn world_flags_tick() {
    let due: Vec<u32> = with_learned(|l| {
        let due: Vec<u32> = l.settling.iter().filter(|(_, t)| t.elapsed() >= WORLD_SETTLE).map(|(id, _)| *id).collect();
        for id in &due {
            l.settling.remove(id);
        }
        due.into_iter().filter(|id| !l.transient.contains(id)).collect()
    })
    .unwrap_or_default();
    if due.is_empty() || !in_session() || !crate::solo_rules::live_world_flags() {
        return;
    }
    for id in due {
        let step = npc_steps::settled(id);
        if game_syncs(id) {
            continue;
        }
        if let Some(step) = step {
            if flag_value(id) == Some(true) {
                npc_steps::send_settled(step);
            }
            continue;
        }
        if flag_value(id) == Some(true) {
            crate::progress::report(KIND_WORLD, id, own_name());
            // A guest's own change to the host's world: keep it for its own world too.
            if world_type() != 0 {
                home_write(id, true);
            }
        }
    }
}

fn apply(e: &crate::progress::ProgressEvent, lobby: Option<LobbyState>) {
    if !matches!(lobby, Some(LobbyState::Host | LobbyState::Client)) {
        return;
    }
    if host_refuses_story(e.kind, e.id, lobby) {
        log::info!("flag_sync: story flag {} from {} not applied — the main story goes host -> guest only", e.id, e.who);
        return;
    }
    match e.kind {
        progress_kind::GRACE => {
            let already = flag_value(e.id) == Some(true);
            if !already {
                set_flag(e.id);
            }
            if world_type() != 0 {
                crate::grace_map::host_grace_on(e.id);
            }
            // A grace is shared both ways (owner); on a guest the write above reached its own save (the grace groups are
            // its own in another's world), and the setter hook checks its era.
            let name = with_tables(|t| t.graces.get(&e.id).copied()).flatten().and_then(place_name);
            let place = name.unwrap_or_else(|| format!("a site of grace ({})", e.id));
            if !already {
                notice(format!("{} discovered {place}", e.who));
            }
        }
        KIND_OBJECT | KIND_STORY | KIND_WORLD if changed_here_lately(e.id) => {
            let n = HELD_BACK.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 40 {
                log::info!(
                    "flag_sync: {} flag {} from {} not applied — this game changed it in the last {} s",
                    kind_name(e.kind),
                    e.id,
                    e.who,
                    LOCAL_HOLD.as_secs()
                );
            }
        }
        KIND_OBJECT | KIND_BOSS | KIND_DEATH | KIND_STORY | KIND_WORLD => {
            if flag_value(e.id) != Some(true) {
                set_flag(e.id);
                if let Ok(mut m) = LAST_APPLIED.lock() {
                    m.get_or_insert_with(HashMap::new).insert(e.from, std::time::Instant::now());
                }
            }
            if keep_for_own_world(e.id) {
                home_write(e.id, true);
            }
            if e.kind == KIND_BOSS {
                boss_defeated();
                notice(format!("{} defeated a great enemy", e.who));
            }
            log::info!("flag_sync: applied {} flag {} from {}", kind_name(e.kind), e.id, e.who);
        }
        KIND_GIFT => {
            award_lot(e.id);
            item_notice(format!("{} received an item from an NPC — you got a copy", e.who));
        }
        KIND_REMEMBRANCE => {
            let lot = with_tables(|t| t.remembrances.get(&e.id).copied()).flatten();
            match lot {
                _ if !crate::solo_rules::live_boss_rules() => {}
                // The lot's own flag is set: this player already got it (here or before).
                Some(_) if has_remembrance(e.id) => {
                    log::info!("flag_sync: {} got a remembrance (flag {}); this player already has theirs", e.who, e.id);
                }
                Some(lot) => {
                    award_lot(lot);
                    note_remembrance(e.id);
                    if world_type() != 0 && e.id >= 1_000_000_000 {
                        home_write(e.id, true);
                    }
                    item_notice(format!("{} got a remembrance — you received your own copy", e.who));
                }
                None => log::warn!("flag_sync: {} got a remembrance (flag {}) this game does not know", e.who, e.id),
            }
        }
        KIND_GIFT_ITEM => {
            let mut parts = e.who.split('|');
            let name = parts.next().unwrap_or("Your partner").to_string();
            let category = parts.next().and_then(|v| v.parse::<i32>().ok());
            let qty = parts.next().and_then(|v| v.parse::<i32>().ok()).unwrap_or(1);
            if qty <= 0 {
                // An older build's report of a hand-in (an item taken, not given).
                log::info!("flag_sync: {name} handed item {} to an NPC — nothing given here", e.id);
            } else if let Some(category) = category
                && crate::solo_rules::live_npc_item_gifts()
            {
                give_item(category, e.id as i32, qty.clamp(1, 99));
                item_notice(format!("{name} received an item from an NPC — you got a copy"));
            }
        }
        crate::talk_sync::KIND_LINE | crate::talk_sync::KIND_END => crate::talk_sync::on_progress(e.kind, e.id, &e.who),
        npc_steps::KIND_STEP => npc_steps::apply(e, lobby),
        handins::KIND_HANDIN_COUNT => handins::on_count(e),
        handins::KIND_HANDIN => handins::on_handin(e),
        KIND_GRACE_OFF => {
            if world_type() != 0 && crate::solo_rules::live_world_changes() && is_grace(e.id) {
                if flag_value(e.id) == Some(true) {
                    set_flag_to(e.id, false);
                }
                crate::grace_map::host_grace_off(e.id);
                // The grace groups are this guest's own save in another's world: the write above (or its mirror from
                // grace_map's overlay) turned it off at home too.
                log::info!("flag_sync: grace {} turned off by {}'s world change — off in this character's own world too", e.id, e.who);
            }
        }
        KIND_STORY_OFF if changed_here_lately(e.id) => {}
        KIND_STORY_OFF => {
            if flag_value(e.id) == Some(true) {
                set_flag_to(e.id, false);
                log::info!("flag_sync: cleared quest flag {} from {}", e.id, e.who);
            }
            if keep_for_own_world(e.id) {
                home_write(e.id, false);
            }
        }
        // The old follow-on-arrival report (an older build): followed at the trip's start now.
        crate::travel::KIND_TRAVEL => {}
        crate::travel::KIND_TRAVEL_START => crate::travel::offer_start(e.from, &e.who),
        crate::follow_host::KIND_MOVED => crate::follow_host::on_moved(e.from, &e.who),
        crate::solo_rules::KIND_OWNERS_PLEASE => crate::solo_rules::owners_requested(e.from),
        crate::show_players::KIND_LOADED => {
            crate::show_players::on_loaded(e.from);
            crate::spirit_share::member_loaded();
        }
        crate::instant_join::KIND_REST => crate::instant_join::on_rest(&e.who),
        crate::ending::KIND_ENDING => crate::ending::on_host_ending(e.id, &e.who),
        crate::grace_map::KIND_GRACE_MAP => crate::grace_map::on_host_group(e.id, &e.who),
        crate::items_both::KIND_TREASURE | crate::items_both::KIND_EVENT_LOT => crate::items_both::on_progress(e.kind, e.id, &e.who),
        crate::spectate_hud::KIND_VITALS => crate::spectate_hud::on_vitals(e.from, &e.who),
        crate::spectate_hud::KIND_WATCHING => crate::spectate_hud::on_watching(),
        crate::spectate_items::KIND_ITEMS => crate::spectate_items::on_items(e.from, &e.who),
        crate::respawn_target::KIND_SPOT => crate::respawn_target::on_spot(e.from, &e.who),
        other => log::warn!("flag_sync: unknown progress kind {other} from {}", e.who),
    }
}

fn kind_name(kind: u8) -> &'static str {
    match kind {
        KIND_OBJECT => "object",
        KIND_BOSS => "boss",
        KIND_DEATH => "death",
        KIND_STORY => "story/quest",
        KIND_WORLD => "map block",
        KIND_GRACE_OFF => "grace off",
        _ => "?",
    }
}

/// The game's own write into this character's OWN world while it is in another's (static, 2.7.2.0;
/// docs/WORLD-CHANGES-PLAN.md "Revision"): `0x1405D3600(flagman, &id, state, &tag)` asks whether the id's group points
/// at the own save (`0x1405D5380`), points it there for the one write if not (`0x1405D5690`: the group's block of the
/// main array `[flagman+0x28]`, which is the save's event-flag data, or the own tile buffer of `+0x188`), sets the flag
/// with the normal setter `0x1405D3410` (log 1) and points the group back at the other world's set (`0x1405D5890`).
/// `0x1405D2660(flagman, &id)` reads the same way. GameMan's flag wrappers (`0x14067E6E0` / `0x14067E560`) call them
/// while GameMan+0xB28 is set. Neither has a relative instruction in the bytes checked.
const HOME_SET_OFFSET: usize = 0x1_405d_3600 - 0x1_4000_0000;
const HOME_SET_PROLOGUE: [u8; 21] = [
    0x48, 0x89, 0x5C, 0x24, 0x10, 0x48, 0x89, 0x6C, 0x24, 0x18, 0x48, 0x89, 0x7C, 0x24, 0x20, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x30,
];
const HOME_GET_OFFSET: usize = 0x1_405d_2660 - 0x1_4000_0000;
const HOME_GET_PROLOGUE: [u8; 19] =
    [0x48, 0x89, 0x5C, 0x24, 0x18, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x83, 0x3A, 0x00, 0x48, 0x8B, 0xDA, 0x48, 0x8B, 0xF9];

/// Our own write into the own world is running (the setter hook runs nested and must not mirror or report it).
static HOME_WRITING: AtomicBool = AtomicBool::new(false);
static HOME_LOGS: AtomicU32 = AtomicU32::new(0);
static HOME_MISSING_LOGGED: AtomicBool = AtomicBool::new(false);
/// A world-change flag reached this character's own world in this session (instant_leave: home through a load).
static WORLD_CHANGED: AtomicBool = AtomicBool::new(false);
/// Graces lit on this guest in another's world, waiting for their era check (next frame, outside the game's setter).
static ERA_PENDING: Mutex<Vec<u32>> = Mutex::new(Vec::new());
/// Graces taken back out of the own save for their era (lit there again if a world change brings it).
static ERA_HELD: Mutex<Option<HashSet<u32>>> = Mutex::new(None);
/// A world-change flag was written: the held graces are checked again.
static ERA_RECHECK: AtomicBool = AtomicBool::new(false);

/// Whether an id is written by [`home_write`]: not a grace group's (60-89: the guest's own save in another's world
/// already, or grace_map's overlay mirrored there; the home setter would point an overlaid group away from it), not an
/// ending request (ending.rs).
fn home_writable(id: u32) -> bool {
    id != 0 && !(60_000..90_000).contains(&id) && !crate::ending::is_request(id)
}

fn home_functions() -> Option<(usize, usize, usize)> {
    let base = BASE.load(Ordering::Relaxed);
    let man = peek::<usize>(base + FLAG_MAN_OFFSET);
    let (set, get) = (base + HOME_SET_OFFSET, base + HOME_GET_OFFSET);
    if man < 0x10000 || !ARMED.load(Ordering::Relaxed) {
        return None;
    }
    if !code_reads(set, &HOME_SET_PROLOGUE) || !code_reads(get, &HOME_GET_PROLOGUE) {
        if !HOME_MISSING_LOGGED.swap(true, Ordering::Relaxed) {
            log::warn!("flag_sync: the game's own-world flag setter / getter moved; changes in another's world stay there");
        }
        return None;
    }
    Some((man, set, get))
}

/// The value a flag has in this character's own world (in its own world: the flag itself; a grace group's: its own
/// save bit, grace_map).
pub(crate) fn home_value(id: u32) -> Option<bool> {
    if id == 0 {
        return None;
    }
    if world_type() == 0 {
        return flag_value(id);
    }
    if (60_000..90_000).contains(&id) {
        return crate::grace_map::own_value(id);
    }
    let (man, _, get) = home_functions()?;
    let id_slot = id;
    // SAFETY: the byte-checked own-world getter (rcx flagman, rdx &id) -> al, on the game thread.
    let v = unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, *const u32) -> u8>(get)(man, &id_slot) };
    Some(v != 0)
}

/// Write a flag's state into this character's own world at the moment it changes in another's world (a guest), with
/// the game's own home-world setter: the own save data holds it at once, so a crash or a quit in the session loses
/// nothing (owner, 2026-12-03: "It should apply them to the guest world when it happens like the host"). Returns
/// whether the own world reads that state afterwards.
fn home_write(id: u32, on: bool) -> bool {
    if world_type() == 0 || !home_writable(id) || !crate::solo_rules::live_world_changes() {
        return false;
    }
    let Some((man, set, _)) = home_functions() else {
        return false;
    };
    if home_value(id) == Some(on) {
        return true;
    }
    static NAME: &[u8] = b"unseamless-coop::flag_sync home\0";
    #[repr(C)]
    struct Tag {
        kind: u8,
        pad: [u8; 7],
        name: *const u8,
    }
    let tag = Tag { kind: 1, pad: [0; 7], name: NAME.as_ptr() };
    let id_slot = id;
    let applying = APPLYING.swap(true, Ordering::Relaxed);
    HOME_WRITING.store(true, Ordering::Relaxed);
    // SAFETY: the byte-checked own-world setter (rcx flagman, rdx &id, r8b state, r9 &tag), on the game thread, with the
    // argument shapes GameMan's wrapper `0x14067E6E0` passes; it reaches the normal setter through our hook.
    unsafe {
        std::mem::transmute::<usize, extern "win64" fn(usize, *const u32, u8, *const Tag)>(set)(man, &id_slot, u8::from(on), &tag);
    }
    HOME_WRITING.store(false, Ordering::Relaxed);
    APPLYING.store(applying, Ordering::Relaxed);
    let ok = home_value(id) == Some(on);
    if ok && WORLD_CHANGE_FLAGS.contains(&id) {
        WORLD_CHANGED.store(true, Ordering::Relaxed);
        ERA_RECHECK.store(true, Ordering::Relaxed);
        log::info!("flag_sync: world change flag {id} {} in this character's own world now", if on { "on" } else { "off" });
    } else if HOME_LOGS.fetch_add(1, Ordering::Relaxed) < 2000 {
        let state = if on { "on" } else { "off" };
        let result = if ok { "written" } else { "NOT taken" };
        log::info!("flag_sync: own world: flag {id} {state} {result}");
    }
    ok
}

/// Per frame: the era check of the graces lit on this guest in another's world (docs/WORLD-CHANGES-PLAN.md fix 3): a
/// grace whose map is in another era than this character's own world (Farum Azula before its Erdtree burned, ...) is
/// taken back out of its own save; one held back is lit there again once a world change done together brings its era.
fn era_tick() {
    let pending = ERA_PENDING.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
    if world_type() == 0 {
        WORLD_CHANGED.store(false, Ordering::Relaxed);
        if let Ok(mut h) = ERA_HELD.lock() {
            *h = None;
        }
        return;
    }
    let recheck = ERA_RECHECK.swap(false, Ordering::Relaxed);
    if !crate::solo_rules::live_world_changes() {
        return;
    }
    let home_on = |f: u32| home_value(f) == Some(true);
    for id in pending {
        if era_ok(id, home_on) {
            continue;
        }
        let done = crate::grace_map::set_own(id, false);
        log::info!("flag_sync: grace {id} is of another era than this character's own world — kept out of it (done {done})");
        if let Ok(mut h) = ERA_HELD.lock() {
            h.get_or_insert_with(HashSet::new).insert(id);
        }
    }
    if recheck {
        let held: Vec<u32> = ERA_HELD.lock().ok().and_then(|h| h.as_ref().map(|s| s.iter().copied().collect())).unwrap_or_default();
        for id in held {
            if era_ok(id, home_on) && flag_value(id) == Some(true) {
                let done = crate::grace_map::set_own(id, true);
                log::info!("flag_sync: grace {id}'s era came with the world change — lit in this character's own world (done {done})");
                if let Ok(mut h) = ERA_HELD.lock()
                    && let Some(s) = h.as_mut()
                {
                    s.remove(&id);
                }
            }
        }
    }
}

/// The own-world queue file older builds (before 2026-12-03's immediate writes) kept; written into the own world in
/// the next home load and removed, never written any more.
fn pending_file() -> Option<std::path::PathBuf> {
    Some(crate::logger::active_log_dir()?.parent()?.join("pending-world-flags.txt"))
}

/// One character's lines of the old own-world queue: the ids in first-seen order, each id's last state, and every other
/// line (other characters') kept as it is. A line with no name (an older build) belongs to whoever comes home first.
#[derive(Default, Debug)]
struct Queue {
    order: Vec<u32>,
    last: HashMap<u32, bool>,
    others: Vec<String>,
}

fn parse_queue(text: &str, name: &str) -> Queue {
    let mut q = Queue::default();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (who, entry) = match line.rsplit_once('|') {
            Some((who, entry)) => (Some(who), entry),
            None => (None, line),
        };
        if who.is_some_and(|w| w != name) {
            q.others.push(line.to_string());
            continue;
        }
        let (on, digits) = match entry.strip_prefix('-') {
            Some(rest) => (false, rest),
            None => (true, entry),
        };
        let Ok(id) = digits.parse::<u32>() else { continue };
        if q.last.insert(id, on).is_none() {
            q.order.push(id);
        }
    }
    q
}

/// The world-state flag a grace's map needs, and the state it needs, from the event scripts that change the world
/// (static, common.emevd; docs/WORLD-CHANGES-PLAN.md): Farum Azula m13_00 is reached only by the Erdtree's burning
/// (901/902 set 110 first), Ashen Leyndell m11_05 only by the Ashen change (900 sets 300 first), Enir-Ilim m20_01
/// only by the Sealing Tree (330); 900 turns Leyndell's graces 71100-71110 off (they need 300 off).
fn era_needs(area: u8, grid_x: u8, flag: u32) -> Option<(u32, bool)> {
    match (area, grid_x) {
        (13, 0) => Some((110, true)),
        (11, 5) => Some((300, true)),
        (20, 1) => Some((330, true)),
        _ if (71_100..=71_110).contains(&flag) => Some((300, false)),
        _ => None,
    }
}

/// Whether grace `flag` may be lit in a world whose state flags read `own` (true when it has no era).
pub(crate) fn era_ok(flag: u32, own: impl Fn(u32) -> bool) -> bool {
    let place = crate::sdk::with_instance::<SoloParamRepository, _>(|repo| {
        repo.rows::<BonfireWarpParam>().find(|(_, r)| r.eventflag_id() == flag).map(|(_, r)| (r.area_no(), r.grid_x_no()))
    })
    .flatten();
    let Some((area, gx)) = place else { return true };
    era_needs(area, gx, flag).is_none_or(|(state, on)| own(state) == on)
}

/// Flags that start or finish a world change (the scripts of docs/WORLD-CHANGES-PLAN.md): once one reached the own
/// world in a session, a guest goes home through a load, never in place (instant_leave), so its own world's map and
/// scripts load in the new era.
const WORLD_CHANGE_FLAGS: [u32; 13] = [110, 111, 112, 118, 300, 301, 330, 9116, 20_010_196, 1_054_539_200, 1_054_539_201, 1_054_539_205, 1_054_539_206];

/// Whether a world change reached this character's own world in this session (instant_leave refuses then).
pub(crate) fn world_change_waits() -> bool {
    crate::solo_rules::live_world_changes() && WORLD_CHANGED.load(Ordering::Relaxed)
}

/// Write this character's flags of an old queue file into its own world (`when` names the moment for the log). Returns the number
/// written. With `keep_failed`, a flag the store would not take stays queued (the after-load write tries again).
fn write_home_queue(when: &str, keep_failed: bool) -> usize {
    let Some(path) = pending_file() else {
        return 0;
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return 0;
    };
    let q = parse_queue(&text, &own_name());
    if q.order.is_empty() {
        return 0;
    }
    let eras = crate::solo_rules::live_world_changes();
    // Everything but the graces first, so a grace's era reads the world state this queue brings.
    let (graces, rest): (Vec<u32>, Vec<u32>) = q.order.iter().copied().partition(|id| is_grace(*id));
    let (mut written, mut failed, mut held) = (Vec::new(), Vec::new(), Vec::new());
    for id in rest.into_iter().chain(graces) {
        let mut on = q.last.get(&id).copied().unwrap_or(true);
        if on && eras && is_grace(id) && !era_ok(id, |f| flag_value(f) == Some(true)) {
            held.push(id);
            on = false;
        }
        if flag_value(id) == Some(on) {
            continue;
        }
        set_flag_to(id, on);
        if flag_value(id) == Some(on) {
            written.push(if on { id.to_string() } else { format!("-{id}") });
        } else {
            failed.push((id, on));
        }
    }
    let name = own_name();
    let mut keep: Vec<String> = q.others;
    if keep_failed {
        keep.extend(failed.iter().map(|(id, on)| if *on { format!("{name}|{id}") } else { format!("{name}|-{id}") }));
    }
    if keep.is_empty() {
        let _ = std::fs::remove_file(&path);
    } else {
        let _ = std::fs::write(&path, keep.join("\n") + "\n");
    }
    log::info!(
        "flag_sync: home ({when}) — wrote {} of {} world flags kept from the host's world, {} not taken{}",
        written.len(),
        q.order.len(),
        failed.len(),
        if keep_failed && !failed.is_empty() { " (tried again after the load)" } else { "" }
    );
    for chunk in written.chunks(40) {
        log::info!("flag_sync: home ({when}) — written: {}", chunk.join(" "));
    }
    if !held.is_empty() {
        log::info!("flag_sync: home ({when}) — era graces held back (this world is not in their era): {held:?}");
    }
    if !failed.is_empty() {
        log::info!("flag_sync: home ({when}) — not taken: {:?}", failed.iter().map(|(id, _)| *id).collect::<Vec<_>>());
    }
    written.len()
}

/// The home load's group-index rebuild `0x1405D0610(flagman)` (prologue 18 bytes, no relative instruction). Its
/// callers are the MoveMapStep constructor `0x140AF40A0` only: the own-world path (return `0x140AF4910`, right after
/// `0x1405D20C0(fm, 0)` pointed every group back at this character's save and `0x1405D0920` freed the host-world
/// copy) and the join path (`0x140AF49E4`). The map's event scripts start later in the load, so flags written here
/// are what they see first (docs/WORLD-CHANGES-PLAN.md fix 4); the join path calls the game's setter at the same
/// point for flag 2052 (`0x140AF4AB8`).
const GROUP_REBUILD_OFFSET: usize = 0x1_405d_0610 - 0x1_4000_0000;
const GROUP_REBUILD_PROLOGUE: [u8; 18] =
    [0x48, 0x8B, 0xC4, 0x55, 0x57, 0x41, 0x54, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8B, 0xEC, 0x48, 0x83, 0xEC, 0x50];
const RET_GROUP_REBUILD_OWN: usize = 0xAF_4910;

fn gate_group_rebuild(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(BASE.load(Ordering::Relaxed)) } else { 0 };
    let ret = call_original(r, ori);
    if caller == RET_GROUP_REBUILD_OWN && crate::solo_rules::live_world_changes() && world_type() == 0 {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            if write_home_queue("in the load, before the map's scripts", true) > 0 {
                HOME_WRITTEN_IN_LOAD.store(true, Ordering::Relaxed);
            }
        }));
    }
    ret as usize
}

/// The early write wrote something (the notice comes once the player is back).
static HOME_WRITTEN_IN_LOAD: AtomicBool = AtomicBool::new(false);

fn install_home_write(base: usize) {
    let site = base + GROUP_REBUILD_OFFSET;
    if !code_reads(site, &GROUP_REBUILD_PROLOGUE) {
        log::warn!("flag_sync: the flag group rebuild at {site:#x} moved; the home queue is written after the load only");
        return;
    }
    // SAFETY: a byte-verified function entry (rcx = flagman, no stack arguments); the body forwards to the original.
    match unsafe { hook_closure_retn(site, gate_group_rebuild, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("flag_sync: flag group rebuild hooked at {site:#x} (the home queue is written in the load)");
        }
        Err(e) => log::error!("flag_sync: hooking the flag group rebuild failed: {e:?}"),
    }
}

/// The load (`world_load::seq`) at which this game last caught its own world up.
static HOME_LOAD: AtomicU32 = AtomicU32::new(0);

/// Back in its own world (no session, world type 0, in game): write what the load could not (the fallback), and
/// show the notice.
fn own_world_tick(lobby: Option<LobbyState>) {
    let home = lobby == Some(LobbyState::None)
        && world_type() == 0
        && crate::sdk::with_active_main_player(|_| ()).is_some();
    // The moment its own world finished loading (world_load), not a timer.
    let load = crate::world_load::seq();
    if !home || HOME_LOAD.swap(load, Ordering::Relaxed) == load {
        return;
    }
    let early = HOME_WRITTEN_IN_LOAD.swap(false, Ordering::Relaxed);
    let late = write_home_queue("after the load", false);
    if early || late > 0 {
        notice("Your world caught up with the changes from the co-op session".to_string());
    }
}

#[cfg(test)]
mod world_change_tests {
    use super::*;

    #[test]
    fn each_world_era_map_needs_its_own_change() {
        // Farum Azula, Ashen Leyndell, Enir-Ilim: reached only after their change.
        assert_eq!(era_needs(13, 0, 71_300), Some((110, true)));
        assert_eq!(era_needs(11, 5, 71_120), Some((300, true)));
        assert_eq!(era_needs(20, 1, 76_900), Some((330, true)));
        // Old Leyndell's graces that the Ashen change turns off.
        assert_eq!(era_needs(11, 0, 71_100), Some((300, false)));
        assert_eq!(era_needs(11, 0, 71_110), Some((300, false)));
        // Anything else has no era: Leyndell outside that range, the open world, the Roundtable.
        assert_eq!(era_needs(11, 0, 71_111), None);
        assert_eq!(era_needs(60, 42, 76_101), None);
        assert_eq!(era_needs(11, 10, 71_190), None);
    }

    #[test]
    fn the_queue_belongs_to_its_character_and_the_last_state_wins() {
        let text = "Tarnished|300
Other|110
Tarnished|-71100
Tarnished|9001
Tarnished|-9001
1054539205
Tarnished|71100
";
        let q = parse_queue(text, "Tarnished");
        // Its own lines and the old unnamed line, in first-seen order; another character's line is kept apart.
        assert_eq!(q.order, vec![300, 71_100, 9001, 1_054_539_205]);
        assert_eq!(q.last.get(&71_100), Some(&true));
        assert_eq!(q.last.get(&9001), Some(&false));
        assert_eq!(q.others, vec!["Other|110".to_string()]);
        // The other character gets only its own (and the unnamed) lines.
        let other = parse_queue(text, "Other");
        assert_eq!(other.order, vec![110, 1_054_539_205]);
        assert_eq!(other.others.len(), 5);
    }

    #[test]
    fn a_host_never_takes_a_main_story_flag_from_a_guest() {
        let host = Some(LobbyState::Host);
        // The Frenzied Flame, Melina, a world change: refused on the host, both ways of the switch.
        assert!(host_refuses_story(KIND_STORY, 108, host));
        assert!(host_refuses_story(KIND_STORY_OFF, 111, host));
        assert!(host_refuses_story(KIND_STORY, 300, host));
        // Story progress outside group 0 (a boss's story flag) and the NPC blocks keep their own rules.
        assert!(!host_refuses_story(KIND_STORY, 9_116, host));
        assert!(!host_refuses_story(KIND_STORY, 3_600, host));
        // A guest still takes them from its host; other kinds are untouched.
        assert!(!host_refuses_story(KIND_STORY, 108, Some(LobbyState::Client)));
        assert!(!host_refuses_story(KIND_BOSS, 108, host));
    }

    #[test]
    fn only_the_other_worlds_flags_are_written_home_and_world_changes_are_known() {
        // The grace groups (60-89) are the guest's own save in another's world already; never through the home setter.
        assert!(!home_writable(71_100));
        assert!(!home_writable(60_220));
        assert!(!home_writable(0));
        // Story steps and map-block flags live in the other world's set there: written home.
        assert!(home_writable(110));
        assert!(home_writable(9_116));
        assert!(home_writable(1_054_539_205));
        // The world changes that send a guest home through a load.
        for id in [110, 300, 330, 9_116, 20_010_196, 1_054_539_205] {
            assert!(WORLD_CHANGE_FLAGS.contains(&id), "{id}");
        }
        assert!(!WORLD_CHANGE_FLAGS.contains(&1_042_363_740));
        assert!(!WORLD_CHANGE_FLAGS.contains(&71_100));
    }
}
