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
//! 4698 / 9000 / 9020 / 4651-4653 on the host only). Event-script flags are shared too: under 8 digits as story /
//! quest flags, map-block flags once they stayed on for 20 s (the ones set again on every arrival are learned as
//! temporary and left out). Clears travel as story offs, grace offs and inside NPC steps. Never synced: loot pickups
//! (each player's own). The game's own flag packet (0x1A) is not host-only: any game's networked event-script set sends
//! it, changed or not, so "the game synced it once" is not a property of an id (2026-12-04,
//! docs/plans/2026-12-04/02-world-state-drift.md). A guest writes the flags of the host's world that belong to its own world
//! (story steps, map-block states, see [`keep_for_own_world`]) into its own world at the moment they change, with the
//! game's own home-world setter ([`home_write`]); a crash or quit in the session loses nothing.
//!
//! World changes (2026-12-03, docs/WORLD-CHANGES-PLAN.md, live switch `world_changes`; owner: "It should apply them to
//! the guest world when it happens like the host", no backup file): the host's burning of the Erdtree, the Ashen change
//! and the Sealing Tree reach a guest's own world as they happen; a grace the host's event script turns off is turned
//! off on a settled guest and in its own save (kind 29); a grace lit in a session whose map's era does not match the
//! guest's own world (Farum Azula: 110, Ashen Leyndell: 300, Enir-Ilim: 330, old Leyndell 71100-71110: 300 off) is kept
//! out of its own save (lit again there if a later change brings the era); after a world change a guest goes home
//! through a load, never in place. `pending-world-flags.txt` of older builds is never written into a character any more
//! (test 3, 2026-12-04: its unnamed lines landed on a brand-new character); it is renamed `.retired.txt` on sight.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use eldenring::cs::{
    BonfireWarpParam, CSSessionManager, GameAreaParam, GameDataMan, ItemLotParam_enemy, ItemLotParam_map, LobbyState,
    ShopLineupParam, ShopLineupParam_Recipe, SoloParamRepository,
};
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::protocol::progress_kind;
use unseamless_core::roundtable;
use unseamless_core::story_class::{self, Whose};

use crate::solo_rules::Live;

mod grace_gift;
mod handins;
mod home_pending;
mod melina_share;
// Spec 2026-12-09b/07 (PORT item 176): horse_watch's whistle line.
pub(crate) use melina_share::{whistle_flags_text, whistle_given_text};
mod npc_steps;
mod own_hand_ins;
mod story_repair;

pub(crate) use grace_gift::note_grace_talk_esd;
pub(crate) use home_pending::save_started;

/// The talk ESD id of the talk command running now on the game thread (docs/plans/2026-12-08/06, research 6).
pub(crate) fn talk_esd_running() -> Option<i32> {
    grace_gift::talk_esd_now(BASE.load(Ordering::Relaxed))
}

/// docs/plans/2026-12-08/06-spirit-ashes-in-co-op.md decision 6 (live switch `spirit_stones`, the `note_grace_talk_esd`
/// precedent): a Talk flag set while a rebirth monument's command runs stays this game's own (each player's stone is its
/// own); BuddyGenerator's flag (tag kind 1) is `Other` and never shared either.
fn stone_flag_stays_local(talk: bool, esd: Option<i32>, stone: impl Fn(u32) -> bool, on: bool) -> bool {
    on && talk && esd.and_then(|e| u32::try_from(e).ok()).is_some_and(stone)
}
static STONE_FLAG_LOGS: AtomicU32 = AtomicU32::new(0);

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
/// Two of them write the answer to this game's own claim of a map block (its flags on, its flags off): that block is
/// loading here, whether the loaded list names it yet or not.
const RET_BLOCK_ANSWER: [usize; 2] = [0xC9_CC0A, 0xC9_CD1D];
/// The talk script's give-item command (talk command 104) calling `0x14055DC70` -> `0x140564170`.
const RET_TALK_GIVE_ITEM: usize = 0xEA_A689;
/// EMEVD AwardItemLot (2003[4]/[36]).
const RET_EMEVD_AWARD: usize = 0x56_DFED;

/// The direct item give `0x1405EBC80(category, id, quantity)` (no item lot): talk command 52 and the
/// EMEVD direct gives (2003:43, 2003:24) call it. Melina's Torrent whistle came this way (run 33).
const GIVE_ITEM_OFFSET: usize = 0x1_405e_bc80 - 0x1_4000_0000;
pub(crate) const GIVE_ITEM_PROLOGUE: [u8; 18] =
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
/// A map block's event-script flag that stayed on for [`WORLD_SETTLE`] (a lift, a bridge, an NPC moved), or one the script
/// set as networked, at once ([`networked_now`]; its off goes as [`KIND_STORY_OFF`]).
const KIND_WORLD: u8 = 10;
/// A grace the host's event script turned off (Ashen Capital: Leyndell's graces 71100-71110), docs/WORLD-CHANGES-PLAN.md
/// fix 2: turned off on a guest that has settled in that world, in its own save too.
const KIND_GRACE_OFF: u8 = 29;

// World state drift (2026-12-04, docs/plans/2026-12-04/02-world-state-drift.md): four more kinds (44-47; 40 is
// session_flow's).
/// A flag another game shared differs here only because of the game's own sync: its sender is asked for its state
/// (`id` = the flag, `who` = the asker's name).
const KIND_FLAG_ASK: u8 = 44;
/// The answer (`id` = the flag, `who` = "0|name" or "1|name").
const KIND_FLAG_IS: u8 = 45;
/// A guest that followed a world reset asks the host about its temp map flags (`id` = how many ids, `who` =
/// "name|id,id,..", at most [`TEMP_CHUNK`] ids).
const KIND_TEMP_ASK: u8 = 46;
/// The host's answer (`id` = how many ids, `who` = "name|id+,id-,..": + = on at the host).
const KIND_TEMP_IS: u8 = 47;

/// A held flag's sender is asked this long after its message, then again after each unanswered wait.
const HELD_ASK_AFTER: std::time::Duration = std::time::Duration::from_secs(3);
const HELD_ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
const HELD_TRIES: u8 = 3;
const HELD_MAX: usize = 64;
/// A temp map flag the other game turned on this recently is kept at a followed world reset: the host's own scripts set
/// their flags again 0.2-0.7 s after its reset, a guest follows 1.3-2.2 s after it (live, 2026-12-04).
const RESET_LAG: std::time::Duration = std::time::Duration::from_secs(3);
const RESET_ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
/// Asks in all (the first one included).
const RESET_TRIES: u8 = 2;
/// Ids per message: a `who` is cut at 256 bytes; 14 ids x 12 bytes + a name of at most 48 bytes + 1 = 217.
const TEMP_CHUNK: usize = 14;
/// Ids cleared / asked about per reset (4 messages).
const TEMP_ASK_MAX: usize = 56;
/// Seen temp ids per session.
const TEMP_MAX: usize = 4096;
const RESET_WATCH_FRAMES: u32 = 60;
const RESET_WATCH_IDS: usize = 256;
const RESET_WATCH_LINES: u32 = 40;
const PROOF_MAX_LINES: usize = 5000;
/// Return rvas of the event scripts' networked sets (single, batch): the game sends packet 0x1A after each, also when
/// the flag did not change (static, 2.7.2.0: the single set's call at `0x14056D25D`, the batch form's at `0x14056D3F7`;
/// both byte-checked as direct calls to the setter by [`check_return_sites`]). The second is also
/// `npc_steps::RET_BATCH_NET`; the two constants stay separate.
const RET_EMEVD_NET: [usize; 2] = [0x56_D262, 0x56_D3FC];
/// An event that ended: the game turns the flag of the event's own number on (static `0x1405844E0`, the set at `0x140584574`;
/// live 2026-12-10: every NPC step script a guest's game ends at its first world test leaves its number on, 4619 and 4933 ...).
/// Each game's own bookkeeping, never a quest step (docs/plans/2026-12-28/13).
const RET_EVENT_ENDED: usize = 0x58_4579;
const EVENT_ENDED_CALL_OFFSET: usize = 0x1_4058_456e - 0x1_4000_0000;
const EVENT_ENDED_CALL_PROLOGUE: [u8; 11] = [0x41, 0xB0, 0x01, 0x48, 0x8B, 0xCF, 0xE8, 0x97, 0xEE, 0x04, 0x00];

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
/// kept in `unseamless-coop/transient-flags-2.txt` (build 24; build 23's `transient-flags.txt` is copied in once without
/// the NPC quest and spot groups, where re-asserts taught it manager flags such as 10009514 and 3269, [`carry_old`]).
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
    /// Seen turning on twice in a run (this one or an earlier one). What it decides: [`listed`].
    transient: HashSet<u32>,
    /// Never shared whatever sets them ([`melina_share::seed_extra`]).
    never: HashSet<u32>,
    /// Flags a talk script turned on in this run.
    talk: HashSet<u32>,
    /// How many times each flag turned on this run.
    ons: HashMap<u32, u32>,
    /// Map block flags waiting to settle: id -> when it turned on.
    settling: HashMap<u32, std::time::Instant>,
    /// Flags the event scripts' batch setter turned off (its return site `RET_EMEVD_NET[1]`): id -> the frame.
    batch_offs: HashMap<u32, u32>,
}
static LEARNED: Mutex<Option<Learned>> = Mutex::new(None);
/// Batch offs kept at most (older frames are dropped first). "The same frame" is npc_steps' frame count.
const BATCH_OFFS_MAX: usize = 1024;
static REASSERT_LINES: AtomicU32 = AtomicU32::new(0);
const REASSERT_LINES_MAX: u32 = 50;

/// Event scripts set a burst of flags from this game's own save as an area loads; those are setup,
/// not progress (and a save that is behind would push old quest states onto the other player). Event
/// flags this soon after this game's player came (back) into the world are not shared.
const LOAD_SETTLE: std::time::Duration = std::time::Duration::from_secs(10);
/// When this game's player last became active (None while not active).
static ACTIVE_SINCE: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// When this game's last load (its player no longer active) or world reset began: the world mirror's "since the last
/// load" ([`own_script_set_since_load`]).
static LOAD_MARK: Mutex<Option<std::time::Instant>> = Mutex::new(None);

fn mark_load() {
    if let Ok(mut mark) = LOAD_MARK.lock() {
        *mark = Some(std::time::Instant::now());
    }
}

fn track_load() {
    let active = crate::sdk::with_instance::<eldenring::cs::WorldChrMan, _>(|w| {
        w.main_player.as_ref().is_some_and(|p| fromsoftware_shared::Subclass::superclass(&**p).chr_flags1c8.is_active())
    })
    .unwrap_or(false);
    let mut left = false;
    if let Ok(mut since) = ACTIVE_SINCE.lock() {
        match (active, since.is_some()) {
            (true, false) => *since = Some(std::time::Instant::now()),
            (false, true) => {
                *since = None;
                left = true;
            }
            _ => {}
        }
    }
    if left {
        mark_load();
    }
}

/// A world reset (an instant join's or a rest's) or a flag world mode switch re-runs the event scripts' setup like a
/// load does: the burst of flags that follows is setup, not progress, so the settle window starts again (2026-12-02
/// two-PC runs: after each instant join the guest reported 151 story / quest flags and 65 map flags from that burst,
/// the host applied them, and the guest wrote them into its own world back home).
pub fn world_reset_now() {
    mark_load();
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
    /// Flags the game's own network sync has written here this run. Only with live switch `net_flags_home` off does
    /// this module still leave such a flag to the game for the rest of the run (the same id is set by networked and
    /// plain script sites, so the game does not share every change of it).
    net_synced: HashSet<u32>,
    /// Flags whose last change here was the game's own network sync (not this game's scripts).
    last_by_net: HashSet<u32>,
    /// Last state change made by this game's own code (every caller that is not the game's network receive: event and
    /// talk scripts, ObjActs, the game's own code), by flag id.
    by_script: HashMap<u32, std::time::Instant>,
    /// Last state change made by this game's own event scripts (tag kind 2, not the game's network receive), by flag id
    /// (world_mirror.rs: [`own_script_set_since_load`]; talk and ObjAct changes are left to its 5 s "recent" rule).
    by_event: HashMap<u32, std::time::Instant>,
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
            l.by_script.insert(id, std::time::Instant::now());
        }
    }
}

/// How long ago this game's own code (not the game's network receive) last changed a flag, when that is within
/// [`LOCAL_HOLD`]: such a flag is this game's scripts' to drive, and another game's state is never applied over it.
fn own_scripts_lately(id: u32) -> Option<std::time::Duration> {
    LOCAL_CHANGES
        .lock()
        .ok()
        .and_then(|g| g.as_ref().and_then(|l| l.by_script.get(&id).map(|t| t.elapsed())))
        .filter(|d| *d < LOCAL_HOLD)
}

/// Whether this game's own event scripts (not its talk scripts or ObjActs, not the game's network receive) changed a
/// flag since its last load or world reset began (world_mirror.rs: a guest's own local signals, such as Stormveil's
/// 10009350, are never mirrored over; a guest's own talk flags are held by the mirror's 5 s "recent" rule only, decision
/// 3, so the host's later step of the same quest still reaches this view). Build 23's `own_scripts_lately` answers only
/// within [`LOCAL_HOLD`] and counts talk changes too.
pub(crate) fn own_script_set_since_load(id: u32) -> bool {
    let mark = LOAD_MARK.lock().ok().and_then(|m| *m);
    let at = LOCAL_CHANGES.lock().ok().and_then(|g| g.as_ref().and_then(|l| l.by_event.get(&id).copied()));
    set_since(at, mark)
}

/// This game's own event script changed a flag (gate_set_flag, outside after_set).
fn note_event_change(id: u32) {
    if let Ok(mut guard) = LOCAL_CHANGES.lock() {
        guard.get_or_insert_with(LocalChanges::default).by_event.insert(id, std::time::Instant::now());
    }
}

/// What the learner and the world mirror note of one set (gate_set_flag, after the original; docs/plans/2026-12-07c/
/// 08-world-mirror-npcs.md; outside after_set, which spec 07 changes): a change by the event scripts' batch setter to
/// off (its return site `RET_EMEVD_NET[1]`; an on of the same id later in the frame is a re-assert, [`note_on`]), and
/// any change by this game's own event scripts (tag kind 2, not the network receive). In a session only, as after_set.
fn learn_note(id: u32, old: bool, on: bool, caller: usize, tag_kind: u8) {
    if id == 0 || on == old || !in_session() {
        return;
    }
    if !RET_NET_RECEIVED.contains(&caller) {
        npc_steps::changed(id, old);
    }
    if batch_off(on, caller) {
        let frame = npc_steps::frame();
        let _ = with_learned(|l| note_batch_off(l, id, frame));
    }
    if own_event_set(tag_kind, caller) {
        note_event_change(id);
    }
}

/// The event scripts' batch setter turning a flag off (pure).
fn batch_off(on: bool, caller: usize) -> bool {
    !on && caller == RET_EMEVD_NET[1]
}

/// A set by this game's own event scripts (pure): an event script's tag (kind 2), not the game's network receive. Talk
/// scripts (kind 3) and ObjActs (kind 6) are not.
fn own_event_set(tag_kind: u8, caller: usize) -> bool {
    tag_kind == 2 && !RET_NET_RECEIVED.contains(&caller)
}

/// Whether a change at `at` came at or after `mark` (pure; no mark yet: any change counts).
fn set_since(at: Option<std::time::Instant>, mark: Option<std::time::Instant>) -> bool {
    match (at, mark) {
        (Some(at), Some(mark)) => at >= mark,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// Whether this game changed a flag (its own code or the game's network sync) in the last `within` (world_mirror.rs:
/// [`unseamless_core::world_mirror::RECENT`], a guest's own talk flags on their way to the host).
pub(crate) fn changed_here_within(id: u32, within: std::time::Duration) -> bool {
    LOCAL_CHANGES
        .lock()
        .ok()
        .and_then(|g| g.as_ref().and_then(|l| l.at.get(&id).map(|t| t.elapsed() < within)))
        .unwrap_or(false)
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

/// How long this game's player has been in the world since its last load or world reset (None while it is not).
pub(crate) fn in_world_for() -> Option<std::time::Duration> {
    ACTIVE_SINCE.lock().ok().and_then(|s| *s).map(|t| t.elapsed())
}

/// Whether this game's player has been in the world for [`LOAD_SETTLE`].
fn settled_in_world() -> bool {
    ACTIVE_SINCE.lock().ok().and_then(|s| *s).is_some_and(|t| t.elapsed() >= LOAD_SETTLE)
}

/// The learned temporary flags (build 24 on).
const TRANSIENT_FILE: &str = "transient-flags-2.txt";
/// Build 23's file: copied into [`TRANSIENT_FILE`] once, without the NPC quest and spot groups ([`carry_old`]), and left
/// in place (a rollback to build 23 still finds it).
const OLD_TRANSIENT_FILE: &str = "transient-flags.txt";

fn transient_file() -> Option<std::path::PathBuf> {
    Some(crate::logger::active_log_dir()?.parent()?.join(TRANSIENT_FILE))
}

/// Whether an entry of build 23's learned list is carried into build 24's (pure): every one but the NPC quest blocks
/// (3000-4999, global groups 3 and 4) and the map blocks' spot groups (thousands digit 9 of an 8- or 10-digit id). There
/// build 23 learned NPC managers' re-asserts as temporary (10009514, 3269: decision 5), and the world mirror carries
/// those families to a guest; the rest (doors, arrivals, fights: runs 32-33) were learned rightly and stay learned.
fn carried(id: u32) -> bool {
    let quest = (3_000..5_000).contains(&id);
    let spot = id >= 10_000_000 && (id / 1000) % 10 == 9;
    !quest && !spot
}

/// Build 24's first start in `dir`: build 23's learned list (`transient-flags.txt`, left in place) copied into
/// `transient-flags-2.txt` without the entries [`carried`] leaves out. (kept, left out); None when the new file is
/// already there or there is no old one (or the new one cannot be written).
fn carry_old(dir: &std::path::Path) -> Option<(usize, usize)> {
    let (old, new) = (dir.join(OLD_TRANSIENT_FILE), dir.join(TRANSIENT_FILE));
    if new.exists() || !old.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(&old).ok()?;
    let ids: Vec<u32> = text.lines().filter_map(|l| l.trim().parse::<u32>().ok()).collect();
    let kept: Vec<u32> = ids.iter().copied().filter(|id| carried(*id)).collect();
    let body: String = kept.iter().map(|id| format!("{id}\n")).collect();
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&new).ok()?;
    f.write_all(body.as_bytes()).ok()?;
    Some((kept.len(), ids.len() - kept.len()))
}

fn with_learned<R>(f: impl FnOnce(&mut Learned) -> R) -> Option<R> {
    let mut guard = LEARNED.lock().ok()?;
    let l = guard.get_or_insert_with(Learned::default);
    if !l.loaded {
        l.loaded = true;
        l.transient.extend(TRANSIENT_SEED);
        // The grace conversation's flags (live switch `melina_share`, chosen here once a run): never shared.
        l.transient.extend(melina_share::seed_extra());
        l.never.extend(melina_share::seed_extra());
        // docs/plans/2026-12-07c/08-world-mirror-npcs.md decision 5: build 23's file learned re-asserted manager flags
        // (10009514, 3269) for good; its entries outside the NPC quest and spot groups are carried over once.
        if let Some((kept, left)) = crate::logger::active_log_dir().and_then(|d| d.parent().and_then(carry_old)) {
            log::info!(
                "flag_sync: the old transient file was read once: {kept} entries carried into {TRANSIENT_FILE}, {left} left out (NPC quest blocks and spot groups); the old file stays for build 23"
            );
        }
        if let Some(text) = transient_file().and_then(|p| std::fs::read_to_string(p).ok()) {
            let ids: Vec<u32> = text.lines().filter_map(|v| v.trim().parse::<u32>().ok()).collect();
            let ignored = ids.iter().filter(|id| story_class::never_learned(**id)).count();
            log::info!(
                "flag_sync: transient list: {} read, {ignored} ignored (NPC quest blocks and boss-story flags are never temporary; live switch story_flags_kept)",
                ids.len()
            );
            l.transient.extend(ids);
        }
    }
    Some(f(l))
}

/// What one "on" did to the learner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LearnOn {
    /// The batch setter's off of the same id in the same frame came first: the flag never changed; not counted.
    Reasserted,
    /// Not a flag that can be learned (`learnable` false): nothing noted.
    NotCounted,
    Counted,
    /// The second on of the run: temporary from now on.
    NowTransient,
}

/// The batch setter turned `id` off in frame `frame` (pure apart from `l`).
fn note_batch_off(l: &mut Learned, id: u32, frame: u32) {
    if l.batch_offs.len() >= BATCH_OFFS_MAX {
        l.batch_offs.retain(|_, f| *f == frame);
    }
    l.batch_offs.insert(id, frame);
}

/// Count an "on" of `id` in frame `frame` (pure apart from `l`): after the batch setter's off of the same id in the same
/// frame it is a re-assert (an NPC manager's "range off, then one on": H 02:12:43, 10009514), not a second on; else the
/// second on of the run makes the flag transient. Only a `learnable` one is counted ([`learnable`]).
fn learn_on(l: &mut Learned, id: u32, frame: u32, learnable: bool) -> LearnOn {
    let off = l.batch_offs.remove(&id);
    if unseamless_core::world_mirror::reasserted(off.is_some(), off == Some(frame)) {
        return LearnOn::Reasserted;
    }
    if !learnable {
        return LearnOn::NotCounted;
    }
    let n = l.ons.entry(id).or_insert(0);
    *n += 1;
    if *n >= 2 && l.transient.insert(id) {
        l.settling.remove(&id);
        LearnOn::NowTransient
    } else {
        LearnOn::Counted
    }
}

/// A flag turned on in this game: counts it; the second time in a run it becomes transient (kept in the
/// file). Returns whether the on is not shared: the flag is transient, or the on only re-asserted it (the batch setter's
/// off of the same id in this frame: nothing changed, so neither the on nor that off is shared; the off npc_steps holds
/// is dropped). `talk`: a talk script set it.
fn note_on(id: u32, talk: bool) -> bool {
    let frame = npc_steps::frame();
    let kept = crate::solo_rules::live_story_flags_kept();
    with_learned(|l| {
        if talk {
            l.talk.insert(id);
        }
        let learnable = learnable(l, id, kept);
        match learn_on(l, id, frame, learnable) {
            LearnOn::Reasserted => {
                npc_steps::drop_off(id);
                if crate::door_watch::take_line(&REASSERT_LINES, REASSERT_LINES_MAX, "flag_sync: re-asserted flags") {
                    log::info!("flag_sync: flag {id} re-asserted (batch off + on in one frame) - not counted, not shared");
                }
                return true;
            }
            LearnOn::NowTransient => {
                log::info!("flag_sync: flag {id} turned on again this run — treated as temporary state from now on");
                if let Some(path) = transient_file() {
                    use std::io::Write;
                    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                        let _ = writeln!(f, "{id}");
                    }
                }
            }
            LearnOn::Counted | LearnOn::NotCounted => {}
        }
        listed(l, id, kept)
    })
    .unwrap_or(true)
}

/// Whether a second "on" of `id` proves it temporary (pure; docs/plans/2026-12-28/13 decision 3): not for a flag a talk set, nor
/// for an NPC's quest block or a boss's story flag. The learner is from the time when an "off" was not shared; those all are.
/// `kept`: live switch `story_flags_kept`; off, everything is learned (builds 21-28).
fn learnable(l: &Learned, id: u32, kept: bool) -> bool {
    !kept || !(l.talk.contains(&id) || story_class::never_learned(id))
}

/// Whether the learned list keeps `id` from being shared (pure): a flag that cannot be learned is on it only from an older
/// build's file, or for good because it is never shared ([`Learned::never`]).
fn listed(l: &Learned, id: u32, kept: bool) -> bool {
    l.never.contains(&id) || (l.transient.contains(&id) && learnable(l, id, kept))
}

fn is_transient(id: u32) -> bool {
    let kept = crate::solo_rules::live_story_flags_kept();
    with_learned(|l| listed(l, id, kept)).unwrap_or(true)
}

/// Whether a flag is never shared in either direction, whatever the learned list says (npc_steps.rs' received steps).
fn never_shared(id: u32) -> bool {
    if crate::solo_rules::live_story_flags_kept() {
        with_learned(|l| l.never.contains(&id)).unwrap_or(true)
    } else {
        is_transient(id)
    }
}

/// Whose flag `id` is by the shop table and the hand-ins (docs/plans/2026-12-28/13 decisions 1 and 2). With `story_flags_kept`
/// off every flag of the table is the player's own (builds 23-28).
fn whose_in(t: &Tables, id: u32, kept: bool) -> Whose {
    let named = t.per_player.contains(&id);
    if kept {
        story_class::whose(id, t.shop_stock.contains(&id), named)
    } else if named {
        Whose::Own
    } else {
        Whose::NoShopFlag
    }
}

/// [`whose_in`] with the live tables (None: not built yet, or busy).
fn whose(id: u32) -> Option<Whose> {
    let kept = crate::solo_rules::live_story_flags_kept();
    with_tables(|t| whose_in(t, id, kept))
}

/// Whether a flag only the host's NPC step scripts read (`story_class::for_step_scripts`) goes out from here (pure): a guest's own
/// script or talk asks the host's scripts to look again, or says at which grace this player sits. The host's own stays: no
/// other game runs those scripts, and one of these flags flips many times a second there (4318, 2026-12-07). Nor does the
/// "off" of a restart flag say anything: only the script itself clears it.
fn tells_the_host(id: u32, on: bool, class: Class, settled: bool, world: u8) -> bool {
    let by_guest = world != 0 && (class == Class::Talk || (class == Class::Emevd && settled));
    by_guest && (on || !story_class::restart_flag(id))
}

/// A guest's word to the host's NPC step scripts arrives: set as it is, whatever those scripts did with the flag a moment ago
/// (they clear it every time they start). On a guest: refused, it runs none of them.
fn step_script_word(e: &crate::progress::ProgressEvent, lobby: Option<LobbyState>) -> bool {
    if !matches!(e.kind, KIND_STORY | KIND_STORY_OFF)
        || !story_class::for_step_scripts(e.id)
        || !crate::solo_rules::live_story_flags_kept()
    {
        return false;
    }
    let on = e.kind == KIND_STORY;
    let taken = lobby == Some(LobbyState::Host) && flag_value(e.id) != Some(on) && set_flag_to(e.id, on);
    if capped(&STEP_SCRIPT_LOGS, 60) {
        let what = if taken { "given to this game's NPC step scripts" } else { "nothing to do here" };
        log::info!("flag_sync: flag {} {} from {} - {what}", e.id, on_off(on), e.who);
    }
    true
}

/// A flag of this player's own by the shop table ([`whose`]), with the switch on (off: builds 23-28 sent one that an event script
/// turned on, and the other game refused it).
fn own_shop_flag(id: u32) -> bool {
    crate::solo_rules::live_story_flags_kept() && whose(id).is_some_and(Whose::is_own)
}

/// A gesture's or a tutorial's "this player has it" (docs/plans/2026-12-28/13 decision 4), or the time this player let pass at its
/// grace, by its name; None with the switch off.
fn own_thing(id: u32) -> Option<&'static str> {
    story_class::own_thing(id).filter(|_| crate::solo_rules::live_story_flags_kept())
}

/// A story / quest flag this game may share: set by a talk script, or by an event script under 10
/// digits; not a per-player flag (merchant stock and Bell Bearings: ShopLineupParam), not temporary.
fn story_flag(id: u32, class: Class) -> bool {
    // Run 34: 8-digit flags (3201xxxx and the like) are dungeon map-block flags, shared like the 10-digit
    // ones (world_flags), not as story; story is 7 digits or fewer.
    let by_script = class == Class::Talk || (class == Class::Emevd && id < 10_000_000 && settled_in_world());
    by_script
        && crate::solo_rules::live_story_flags()
        && !whose(id).is_none_or(Whose::is_own)
        && own_thing(id).is_none()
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
static STEP_SCRIPT_LOGS: AtomicU32 = AtomicU32::new(0);
const FLAG_LOG_MAX: u32 = 20_000;

/// When this game last set an ObjAct flag on itself (`[Object]`: its own door use, or the game's replay of the other
/// game's door use), by flag id (live switch `objact_watch`, log only; docs/plans/2026-12-05/02-wall-and-door-probes.md).
static OBJECT_SETS: Mutex<Option<HashMap<u32, std::time::Instant>>> = Mutex::new(None);
static OBJECT_ALONE_LOGS: AtomicU32 = AtomicU32::new(0);
/// How far back a door use of this game counts for a peer's object flag of the same id.
const OBJECT_USE_WINDOW: std::time::Duration = std::time::Duration::from_secs(10);

/// Whether a peer's object flag arrives with no `[Object]` set of the same id on this game within
/// [`OBJECT_USE_WINDOW`] (pure): the door's use did not reach this game (it was not loaded here), or not yet.
fn object_use_missing(since_last_set: Option<std::time::Duration>) -> bool {
    since_last_set.is_none_or(|d| d > OBJECT_USE_WINDOW)
}

#[derive(Default)]
struct Tables {
    /// Grace event flag -> place name text id.
    graces: HashMap<u32, i32>,
    bosses: HashSet<u32>,
    loot: HashSet<u32>,
    /// Per-player flags by the owner's rules: merchant stock and Bell Bearings (ShopLineupParam and its
    /// recipe table: stock and release flags). Which of them are the story's after all: [`whose_in`].
    per_player: HashSet<u32>,
    /// The stock flags among them.
    shop_stock: HashSet<u32>,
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
    // The game's bytes, read through every hook and patch this mod placed (spec 07, PORT item 149).
    crate::patch::code_matches(site, expected)
}

fn lobby() -> Option<LobbyState> {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| crate::session::read(s).lobby_state)
}

fn in_session() -> bool {
    matches!(lobby(), Some(LobbyState::Host | LobbyState::Client))
}

/// This game's world type for other modules (melina_mirror's probe, travel's arrival).
pub(crate) fn world_type_now() -> u8 {
    world_type()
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
                t.shop_stock.insert(row.event_flag_for_stock());
                t.per_player.insert(row.event_flag_for_release());
            }
            for (_, row) in repo.rows::<ShopLineupParam_Recipe>() {
                t.per_player.insert(row.event_flag_for_stock());
                t.shop_stock.insert(row.event_flag_for_stock());
                t.per_player.insert(row.event_flag_for_release());
            }
            t.per_player.remove(&0);
            t.shop_stock.remove(&0);
            t
        })?;
        if built.graces.is_empty() {
            return None;
        }
        log::info!(
            "flag_sync: tables ready — {} graces, {} boss flags, {} loot flags, {} shop flags ({} the story's, {} hand-ins)",
            built.graces.len(),
            built.bosses.len(),
            built.loot.len(),
            built.per_player.len(),
            built.per_player.iter().filter(|id| whose_in(&built, **id, true) == Whose::Story).count(),
            built.per_player.iter().filter(|id| whose_in(&built, **id, true) == Whose::HandIn).count()
        );
        // Static data question of the pickup write (see `pickup_kept`): an item flag whose id passes the game's own
        // flag-list filter would be carried to the other game by the home setter.
        let mut carried: Vec<u32> = built.loot.iter().copied().filter(|id| volatile_synced(*id)).collect();
        carried.sort_unstable();
        log::info!(
            "flag_sync: {} of {} item flags have ids the game's own flag list carries (e.g. {:?})",
            carried.len(),
            built.loot.len(),
            &carried[..carried.len().min(6)]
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
        match unsafe { crate::hook::place_retn(name, site, body, CallbackOption::None, HookFlags::empty()) } {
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
        check_return_sites(base);
        install_home_write(base);
        npc_steps::install(base);
    }
    // The guest's drop filter: separate as well.
    let site = base + LOT_FILTER_OFFSET;
    if code_reads(site, &LOT_FILTER_PROLOGUE) {
        // SAFETY: a byte-verified function entry; the body forwards to the original.
        match unsafe { crate::hook::place_retn("flag_sync: item-lot filter", site, gate_lot_filter, CallbackOption::None, HookFlags::empty()) } {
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
    match unsafe { crate::hook::place_retn("flag_sync: direct item give", site, gate_give_item, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            GIVE_HOOKED.store(true, Ordering::Relaxed);
            log::info!("flag_sync: direct item give hooked at {site:#x}");
            handins::install(base);
            grace_gift::install(base);
        }
        Err(e) => log::error!("flag_sync: hooking the direct item give failed: {e:?}"),
    }
}

static GIVE_HOOKED: AtomicBool = AtomicBool::new(false);
/// The grace menu's give lines (item 1 of docs/plans/2026-12-06/13-session-side-fixes.md).
const GRACE_GIVE_LOG_MAX: u32 = 200;
static GRACE_GIVE_LOGS: AtomicU32 = AtomicU32::new(0);

/// Build 21 (docs/plans/2026-12-05b/05-melina-torrent-probes.md, live switch `melina_watch`, log only): every direct
/// give, with its caller, before the session check (so a solo give and this mod's own copies show too).
const GIVE_PROBE_LOG_MAX: u32 = 300;
static GIVE_PROBE_LOGS: AtomicU32 = AtomicU32::new(0);
/// The flags of Melina's first meeting (common event 950) read at each of its cutscene messages: 9000 resting, 9001
/// and 9021 the scene's own, 951 and 953 "met" (build 20, H:20409).
const MELINA_FLAGS: [u32; 5] = [9000, 9001, 9021, 951, 953];
const MELINA_FLAG_LOG_MAX: u32 = 60;
static MELINA_FLAG_LOGS: AtomicU32 = AtomicU32::new(0);
/// One message reaches several hooks (the host: the bank-2002 instruction, its play and its 0x68 send in one call; a
/// guest: the 0x68 read and the direct play a frame later): the same values within this time are one message.
const MELINA_SAME_MESSAGE: std::time::Duration = std::time::Duration::from_secs(1);
/// The values and time of the last Melina flag line written.
static MELINA_LAST: Mutex<Option<([Option<bool>; 5], std::time::Instant)>> = Mutex::new(None);
/// Melina's conversation flags set by Talk (build 20: 4653 and 4651 at the scene's end, 4681 at the acceptance): the
/// talk scripts running then are named (talk_sync.rs).
const MELINA_TALK_FLAGS: [u32; 3] = [4651, 4653, 4681];

/// The item-give probe line (pure).
fn give_probe_text(category: i32, id: i32, qty: i32, caller: usize, lobby: Option<LobbyState>, ours: bool) -> String {
    let ours = if ours { "; this mod's own copy" } else { "" };
    format!("flag_sync: item give: category {category} id {id} x{qty} (caller rva {caller:#x}, lobby {lobby:?}{ours})")
}

fn flag_bit(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "1",
        Some(false) => "0",
        None => "?",
    }
}

/// The line of this game's Melina flags at one of event 950's cutscene messages (pure).
fn melina_flags_text(why: &str, values: &[Option<bool>; 5]) -> String {
    let parts: Vec<String> = MELINA_FLAGS.iter().zip(values).map(|(id, v)| format!("{id} {}", flag_bit(*v))).collect();
    format!("flag_sync: cutscene message for event 950 — here {} ({why})", parts.join(" "))
}

/// Whether a Melina flag line is due (pure): not when the last line, written less than [`MELINA_SAME_MESSAGE`] ago,
/// showed the same values (the same message seen by another hook); a changed value is always written.
fn melina_line_due(last: Option<&([Option<bool>; 5], std::time::Instant)>, values: &[Option<bool>; 5], now: std::time::Instant) -> bool {
    !last.is_some_and(|(seen, at)| seen == values && now.saturating_duration_since(*at) < MELINA_SAME_MESSAGE)
}

/// At one of event 950's cutscene messages (cutscene_watch.rs, game thread: the host's 0x68 send, the guest's 0x68
/// read, the event's own cutscene instruction, the play request of one of its scenes): this game's Melina flags (live
/// switch `melina_watch`), once per message ([`melina_line_due`]: the first hook that sees it writes the line).
pub(crate) fn melina_flags_line(why: &str) {
    if !crate::solo_rules::live_melina_watch() {
        return;
    }
    if !crate::door_watch::cap_open(&MELINA_FLAG_LOGS, MELINA_FLAG_LOG_MAX) {
        return;
    }
    let values = MELINA_FLAGS.map(flag_value);
    let now = std::time::Instant::now();
    let Ok(mut last) = MELINA_LAST.try_lock() else { return };
    if !melina_line_due(last.as_ref(), &values, now) {
        return;
    }
    *last = Some((values, now));
    drop(last);
    if crate::door_watch::take_line(&MELINA_FLAG_LOGS, MELINA_FLAG_LOG_MAX, "flag_sync: cutscene messages for event 950") {
        log::info!("{}", melina_flags_text(why, &values));
    }
}

/// After the original: an item an NPC's conversation gave directly is copied to the other players.
/// Event-script gives are logged only (each game runs those scripts itself; a copy could double them).
fn gate_give_item(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let base = BASE.load(Ordering::Relaxed);
        let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(base) } else { 0 };
        let (category, id, qty) = (r.rcx as i32, r.rdx as i32, r.r8 as i32);
        let applying = APPLYING.load(Ordering::Relaxed);
        if crate::solo_rules::live_melina_watch()
            && crate::door_watch::take_line(&GIVE_PROBE_LOGS, GIVE_PROBE_LOG_MAX, "flag_sync: item give")
        {
            log::info!("{}", give_probe_text(category, id, qty, caller, lobby(), applying));
        }
        if applying {
            return;
        }
        // docs/plans/2026-12-06/13-session-side-fixes.md item 1 (live switch `no_grace_gift_copy`): the grace menu is a
        // talk script and uses the same give (a Golden Seed: goods 10010 x-1, then 1001 x1, H:39391-39394); its gives
        // and takes are neither copied nor learned as hand-ins. Off: build 21 (no talk known, no goods guard).
        let grace_on = crate::solo_rules::live_no_grace_gift_copy();
        let grace_talk = if grace_on && caller == RET_TALK_GIVE_DIRECT { grace_gift::grace_talk_now(base) } else { Some(false) };
        let goods_id = if grace_on { grace_gift::goods_of(category, id) } else { -1 };
        let grace_goods: &[(i32, i32)] = if grace_on { &grace_gift::GRACE_GOODS } else { &[] };
        let copy = grace_gift::gift_copy(caller, qty, goods_id, grace_talk, grace_goods);
        // A hand-in (solo play too: its NPC is learned; in a session the others at this step hand theirs in).
        if caller == RET_TALK_GIVE_DIRECT && qty < 0 && copy != grace_gift::Copy::NotGrace {
            handins::handed_in(category, id, -qty);
        }
        if !in_session() || !crate::solo_rules::live_flag_sync() {
            return;
        }
        // Talk command 52 also TAKES items (a hand-in: quantity < 0, the same call); only a gift is copied (2026-12-03:
        // a hand-in was sent as a gift of 1, so the partner gained the item the host handed in).
        if copy == grace_gift::Copy::NotGrace {
            if crate::door_watch::take_line(&GRACE_GIVE_LOGS, GRACE_GIVE_LOG_MAX, "flag_sync: grace menu gives") {
                if qty > 0 {
                    log::info!("flag_sync: the grace menu gave item {id} (x{qty}) — not copied (each player upgrades their own flasks)");
                } else {
                    log::info!("flag_sync: the grace menu took item {id} (x{}) — not a hand-in, not copied", -qty);
                }
            }
        } else if caller == RET_TALK_GIVE_DIRECT && qty <= 0 {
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

/// The id of the event script behind an event-script flag tag (kind 2: `+8` the event), read only when the region cache
/// already holds it: the OS is never asked here, whatever `os_check_budget` says (a log-only read inside the game's
/// flag write; net_watch counts the flags whose event was not read).
fn event_flag_event(tag: usize) -> Option<u32> {
    let ev = peek::<usize>(tag + 8);
    if ev < 0x10000 {
        return None;
    }
    if crate::door_watch::readable_cached(ev, 0x38) { crate::door_watch::event_of(ev).map(|(event, _)| event) } else { None }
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

/// The trampoline type [`call_original`] calls: rcx, rdx, r8, r9 and two stack arguments (the setter's; the other
/// bodies' targets take fewer, PORT item 107).
type OriginalFn = extern "win64" fn(u64, u64, u64, u64, u64, u64) -> u64;
/// The arguments [`call_original`] forwards, for the rows of `hook::RETN_ARITY` (event flag setter, item lot award, direct
/// item give, flag group rebuild, the inventory count).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const CALL_ORIGINAL_FORWARDS: usize = <OriginalFn as crate::hook::Arity>::ARGS;

fn call_original(r: &Registers, ori: usize) -> u64 {
    // The setter takes two stack arguments ([rsp+0x28], [rsp+0x30] at entry): forward them too.
    let (a5, a6) = if r.rsp != 0 {
        (peek::<u64>(r.rsp as usize + 0x28), peek::<u64>(r.rsp as usize + 0x30))
    } else {
        (0, 0)
    };
    // SAFETY: `ori` is ilhook's trampoline; extra arguments are inert for shorter signatures.
    let f: OriginalFn = unsafe { std::mem::transmute(ori) };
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

/// Whether a set comes from the game's flag packets (pure), not from the answer about a block this game asked for.
fn from_flag_packet(caller: usize) -> bool {
    RET_NET_RECEIVED.contains(&caller) && !RET_BLOCK_ANSWER.contains(&caller)
}

fn gate_set_flag(regs: *mut Registers, ori: usize) -> usize {
    // Spec 2026-12-28/03 decision 1 (live switch `temp_flags_follow_map`): the game's own sync turns a temporary flag on
    // for a map the host is in and this guest has not loaded: the original gets the state "off".
    // SAFETY: ilhook entry registers; r8b is the setter's state argument, written before the original reads it.
    unsafe {
        let r = &mut *regs;
        if r.r8 as u8 != 0
            && r.rsp != 0
            && from_flag_packet(peek::<usize>(r.rsp as usize).wrapping_sub(BASE.load(Ordering::Relaxed)))
            && catch_unwind(|| crate::temp_life::refuse(peek::<u32>(r.rdx as usize))).unwrap_or(false)
        {
            r.r8 &= !0xff;
        }
    }
    // SAFETY: as above (read only from here).
    let r = unsafe { &*regs };
    // docs/plans/2026-12-06/09-summon-signs-probe.md: a watched sign flag's value before the set (one load when none is
    // watched).
    let sign_before = sign_flag_before(r);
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
    // What this call was, read once (the lines below read the same registers after the original already).
    let set_id = peek::<u32>(r.rdx as usize);
    let set_on = r.r8 as u8 != 0;
    // docs/plans/2026-12-09b/01 (`title_leave`): MoveMapStep's constructor and destructor set its flag 2000 (atomics).
    if set_id == crate::join_speed::MOVE_MAP_STEP_FLAG {
        crate::join_speed::note_move_map_step(set_on);
    }
    let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(BASE.load(Ordering::Relaxed)) } else { 0 };
    let applying = APPLYING.load(Ordering::Relaxed);
    let home = HOME_WRITING.load(Ordering::Relaxed);
    // docs/plans/2026-12-28/08 (`rest_lock_guard`): who turns the rest scene's lock on and off.
    if set_id == crate::rest_lock::LOCK_FLAG && !home {
        let _ = catch_unwind(|| crate::rest_lock::note(set_on));
    }
    let _ = catch_unwind(|| temp_note(set_id, set_on, caller, applying, home));
    if set_on {
        let _ = catch_unwind(|| crate::temp_life::note_on(set_id));
    }
    // docs/plans/2026-12-08/11: a co-op write still waiting for a save, changed here since by something else.
    let _ = catch_unwind(|| home_pending::setter_change(set_id, applying, caller));
    if let Some((id, Some(old))) = before {
        let tag_kind = peek::<u8>(r.r9 as usize);
        let _ = catch_unwind(|| learn_note(id, old, set_on, caller, tag_kind));
    }
    let _ = catch_unwind(AssertUnwindSafe(|| resend_line(r, before, set_on, caller)));
    if let Some((id, old)) = sign_before
        && !home
    {
        let from_other = RET_NET_RECEIVED.contains(&caller) || (applying && !PICKUP_WRITING.load(Ordering::Relaxed));
        let _ = catch_unwind(AssertUnwindSafe(|| sign_flag_edge(id, old, set_on, from_other)));
    }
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
    // another's world into its own save at once (home_write; the flag lives in that world's set there). An item flag
    // the game's own sync wrote here is the other player's pickup: not noted (live switch `pickup_flags`).
    // (Not for our own write into the own world: home_write's setter runs this hook nested.)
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
            // Nothing while `pickup_kept` writes: it does its own bookkeeping, and an id the game's flag list carries
            // must not be written home behind its back. Nothing while `temp_write` sets a temp flag back to the
            // host's value either: that is the host's state, not a pickup of this character.
            if id != 0 && !own_quiet_write() && with_tables(|t| t.loot.contains(&id)) == Some(true) {
                if switch_on(Live::PickupFlags) && RET_SITES_OK.load(Ordering::Relaxed) {
                    if RET_NET_RECEIVED.contains(&caller) {
                        if capped(&SYNCED_ITEM_LOGS, 20) {
                            log::info!("flag_sync: item flag {id} on from the game's own sync — not this character's pickup, not noted");
                        }
                    } else {
                        crate::items_both::note_taken(id);
                        // The flag of a lot the game itself awarded to this guest goes home whatever its id range (the
                        // award's own setter call already put it on the game's flag list; this adds nothing to that).
                        let awarded_here = caller == RET_ITEM_PICKUP && world_type() != 0;
                        if awarded_here || (keep_for_own_world(id) && in_session()) {
                            let kept = home_write(id, true);
                            // An award whose flag did not reach the own save (the home write is switched off, or was
                            // not taken): remembered for this run, as pickup_kept's callers do, so a copy of the same
                            // lot that arrives later is not given on top of it.
                            if awarded_here && !kept && home_value(id) != Some(true) {
                                crate::items_both::remember_unconfirmed(id);
                            }
                        }
                    }
                } else {
                    crate::items_both::note_taken(id);
                    if keep_for_own_world(id) && in_session() {
                        home_write(id, true);
                    }
                }
            }
        }));
    }
    ret as usize
}

// ---- the summon signs' flags (docs/plans/2026-12-06/09-summon-signs-probe.md, live switch `sign_watch`) -------------
//
// sign_watch.rs fills a small set with the summon and dismiss flags of every NPC sign this game placed or summoned
// from; the setter hook logs each edge of them, with the game that set it. Log only.

/// Sign flags watched at most.
const SIGN_FLAGS_MAX: usize = 32;
static SIGN_FLAGS: [AtomicU32; SIGN_FLAGS_MAX] = [const { AtomicU32::new(0) }; SIGN_FLAGS_MAX];
/// How many of [`SIGN_FLAGS`] are filled (written after the id, read before it).
static SIGN_FLAGS_LEN: AtomicUsize = AtomicUsize::new(0);
/// Serialises [`watch_flag`]'s writers (never held by the setter hook).
static SIGN_FLAGS_ADD: Mutex<()> = Mutex::new(());

/// Whether `id` joins the watched sign flags (pure): not 0 or -1, not already there, room left.
fn sign_flag_joins(watched: &[u32], id: u32) -> bool {
    id != 0 && id != u32::MAX && watched.len() < SIGN_FLAGS_MAX && !watched.contains(&id)
}

/// Watch the edges of sign flag `id` from now on (sign_watch.rs; at most [`SIGN_FLAGS_MAX`] ids a run). Never waits: a
/// busy writer lock skips this call (the next placement or summon of the same sign registers it again).
pub(crate) fn watch_flag(id: u32) {
    let Ok(_writer) = SIGN_FLAGS_ADD.try_lock() else { return };
    let len = SIGN_FLAGS_LEN.load(Ordering::Acquire).min(SIGN_FLAGS_MAX);
    let watched: Vec<u32> = SIGN_FLAGS[..len].iter().map(|f| f.load(Ordering::Relaxed)).collect();
    if !sign_flag_joins(&watched, id) {
        return;
    }
    SIGN_FLAGS[len].store(id, Ordering::Relaxed);
    SIGN_FLAGS_LEN.store(len + 1, Ordering::Release);
}

fn sign_flag_watched(id: u32) -> bool {
    let len = SIGN_FLAGS_LEN.load(Ordering::Acquire).min(SIGN_FLAGS_MAX);
    id != 0 && SIGN_FLAGS[..len].iter().any(|f| f.load(Ordering::Relaxed) == id)
}

/// A watched sign flag's id and value before the setter runs; None (one load) when no sign flag is watched.
fn sign_flag_before(r: &Registers) -> Option<(u32, Option<bool>)> {
    if SIGN_FLAGS_LEN.load(Ordering::Relaxed) == 0 || !ARMED.load(Ordering::Relaxed) || !crate::solo_rules::live_sign_watch() {
        return None;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let id = peek::<u32>(r.rdx as usize);
        sign_flag_watched(id).then(|| (id, flag_value(id)))
    }))
    .ok()
    .flatten()
}

/// Whether a sign flag's set is an edge (pure): the value after differs from the one before; an unread value falls back
/// to what the set asked for.
fn sign_flag_moved(old: Option<bool>, now: Option<bool>, set_on: bool) -> Option<bool> {
    let now = now.unwrap_or(set_on);
    match old {
        Some(old) if old == now => None,
        _ => Some(now),
    }
}

/// `flag_sync: sign flag {id} {on|off} ({this game | from the other game})` (pure).
fn sign_flag_line(id: u32, on: bool, from_other: bool, before_known: bool) -> String {
    let state = if on { "on" } else { "off" };
    let who = if from_other { "from the other game" } else { "this game" };
    let unread = if before_known { "" } else { "; its value before could not be read" };
    format!("flag_sync: sign flag {id} {state} ({who}{unread})")
}

fn sign_flag_edge(id: u32, old: Option<bool>, set_on: bool, from_other: bool) {
    let Some(on) = sign_flag_moved(old, flag_value(id), set_on) else { return };
    if crate::sign_watch::take_line() {
        log::info!("{}", sign_flag_line(id, on, from_other, old.is_some()));
    }
}

/// One of this module's own quiet writes is running ([`pickup_kept`]'s, [`temp_write`]'s): the setter hook's
/// item-flag tail stands back for it.
fn own_quiet_write() -> bool {
    PICKUP_WRITING.load(Ordering::Relaxed) || TEMP_WRITING.load(Ordering::Relaxed)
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
    // Spec 2026-12-07c/07 decision 8 (live switch `roundtable_trip`): a guest's yes to Melina's Roundtable offer (its talk
    // sets 104 or 11109786), counted even when 104 already reads on; the trip is made from travel's tick, never here.
    if state && (id == roundtable::ACCEPTED || id == roundtable::CAME_WITH_MELINA) {
        roundtable_yes(r, id);
    }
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
    // Build 21 (live switch `melina_watch`, log only): which talk scripts run when Melina's conversation flags come on.
    if state && class == Class::Talk && MELINA_TALK_FLAGS.contains(&id) && crate::solo_rules::live_melina_watch() {
        crate::talk_sync::note_talk_flag(id);
    }
    if class == Class::Object
        && state
        && crate::solo_rules::live_objact_watch()
        && let Ok(mut sets) = OBJECT_SETS.try_lock()
    {
        let sets = sets.get_or_insert_with(HashMap::new);
        if sets.len() >= 4096 {
            sets.clear();
        }
        sets.insert(id, std::time::Instant::now());
    }
    if flag_line_open(&FLAG_LINE_CAPS, id, "lines of one flag", unseamless_core::log_budget::FLAG_LINES)
        && FLAG_LOGS.fetch_add(1, Ordering::Relaxed) < FLAG_LOG_MAX
    {
        let name = if kind == 1 { c_string(peek::<usize>(tag + 8)) } else { String::new() };
        let on = if state { "on" } else { "off" };
        log::info!("flag: {id} {on} [{class:?}] tag kind {kind} {name} caller rva {ret:#x} world {}", world_type());
    }
    // An ending / next-journey request (20-24, 30): never shared as a flag; ending.rs holds it and tells the others.
    if crate::ending::is_request(id) {
        return;
    }
    // Spec 2026-12-07c/07 (probe): a Talk flag set while the mirrored Melina's own talk script updates here.
    if class == Class::Talk {
        crate::melina_mirror::note_her_flag(id, state);
    }
    // The trip flag of one world (11109786) is never shared, on or off, and not written home (spec 2026-12-07c/07
    // decision 10; live switch `roundtable_trip`).
    if roundtable::never_shared(id) && crate::solo_rules::live_roundtable_trip() {
        if capped(&TRIP_FLAG_LOGS, 20) {
            log::info!("flag_sync: trip flag {id} {} stays this game's own - never shared", if state { "on" } else { "off" });
        }
        return;
    }
    // "This game's own player entered the boss fight" (docs/plans/2026-12-28/06): each game sets its own, so it is not shared
    // and not written home. A script that sets it for every game at once (a networked set) stays as it is.
    if !RET_EMEVD_NET.contains(&ret) && crate::fight_mark::own_flag(id) {
        return;
    }
    // An NPC step script that ended (spec 2026-12-28/13): the event's own number, not a step.
    if ret == RET_EVENT_ENDED && story_class::npc_block(id) && crate::solo_rules::live_story_flags_kept() {
        return;
    }
    // What only the host's NPC step scripts read (the same spec, Review): never a step, never a guest's own world's.
    if story_class::for_step_scripts(id) && crate::solo_rules::live_story_flags_kept() {
        if tells_the_host(id, state, class, settled_in_world(), world_type()) && crate::solo_rules::live_story_flags() {
            if capped(&STEP_SCRIPT_LOGS, 60) {
                log::info!("flag_sync: flag {id} {} - told to the host's NPC step scripts", on_off(state));
            }
            crate::progress::report(if state { KIND_STORY } else { KIND_STORY_OFF }, id, own_name());
        }
        return;
    }
    // Spec 2026-12-28/13 decision 2: an item handed to a merchant counts for the player who handed it over.
    // (By the id alone: the tables may be busy, and the item is gone already.)
    if story_class::hand_in(id) && crate::solo_rules::live_story_flags_kept() {
        own_hand_ins::handed(id, state, class == Class::Talk);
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
    // A guest's own acceptance of Melina's offer in another's world (live switch `melina_share`): its Talk flags stay
    // its own; the award keeps the whole accepted state in its own save (melina_share.rs). The talk's own 4680 is also a
    // trigger of the guest's acceptance (live switch `melina_share_guest_first`).
    if melina_share::keeps_own(id, state, class == Class::Talk) {
        return;
    }
    if class == Class::Talk
        && stone_flag_stays_local(true, talk_esd_running(), crate::features::summons::is_stone_esd, crate::solo_rules::live_spirit_stones())
    {
        if capped(&STONE_FLAG_LOGS, 50) {
            log::info!("flag_sync: talk flag {id} {} set by a rebirth monument stays this game's own", if state { "on" } else { "off" });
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
        // Spec 2026-12-28/04 decision 6: a networked map flag's off goes like its on.
        if networked_now(id, class, ret, settled_in_world()) {
            if ret != RET_EMEVD_NET[1] || !npc_steps::hold_networked_off(id, ret) {
                send_networked(id, false);
            }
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
    // The host's Roundtable arrival flag (105, set by m11_10's event about 1 s after the load) passes the load settle,
    // so a following guest gets it too (spec 2026-12-07c/07 decision 9; live switch `roundtable_trip`).
    if class == Class::Emevd
        && world_type() == 0
        && crate::solo_rules::live_roundtable_trip()
        && roundtable::arrival_story(id, true, !settled_in_world() && just_loaded_into_roundtable(), !old)
    {
        log::info!("flag_sync: arrival flag {id} shared past load settle");
        crate::progress::report(KIND_STORY, id, own_name());
        return;
    }
    // The other flags under 8 digits an event script turns on within the settle after a load are held (not shared): one
    // line each, at most 200 (spec 2026-12-07c/07).
    if class == Class::Emevd
        && id < 10_000_000
        && !settled_in_world()
        && crate::solo_rules::live_roundtable_trip()
        && let Some(since) = since_active()
        && capped(&SETTLE_HELD_LOGS, 200)
    {
        log::info!("flag_sync: Emevd flag {id} on {:.1} s after a load - held by load settle, not shared", since.as_secs_f32());
    }
    // A remembrance (its reward lot's flag, set when the lot is given): the other player gets their own.
    // docs/plans/2026-12-06/13-session-side-fixes.md item 5 (live switch `net_watch`, log only): a map-block flag an event
    // script turned on, with its event, for net_watch's unshared kill line.
    if kind == 2 && id >= 1_000_000_000 && crate::solo_rules::live_net_watch() {
        crate::net_watch::note_event_flag(id, event_flag_event(tag).unwrap_or(0));
    }
    if crate::solo_rules::live_boss_rules() && let Some(lot) = with_tables(|t| t.remembrances.get(&id).copied()).flatten() {
        log::info!("flag_sync: this player got the remembrance of lot {lot} (flag {id}) — the other players get theirs");
        note_remembrance(id);
        crate::progress::report(KIND_REMEMBRANCE, id, own_name());
    }
    // docs/plans/2026-12-08/09-the-games-own-banners.md decision 4 (live switch `grace_banner_near`): a grace this game lit
    // because the partner touched it (the guest's game lights a host's discovery silently) is the partner's discovery,
    // not this player's: it is not sent back (build 24 echoed it). Its source is recorded for the partner's report.
    if class == Class::Grace && !crate::game_banner::grace_lit(id) {
        if keep_for_own_world(id) && settled_in_world() {
            home_write(id, true);
        }
        return;
    }
    // Spec 2026-12-28/04 decision 6 (live switch `networked_flags_now`): sent at the change, on and off, so neither the 20 s
    // nor the learned temporary list applies.
    if networked_now(id, class, ret, settled_in_world()) && !npc_steps::in_batch(id) {
        send_networked(id, true);
        return;
    }
    let transient = matches!(class, Class::Emevd | Class::Talk) && note_on(id, class == Class::Talk);
    // Spec 2026-12-28/13 decision 4: the gesture or the note itself came to this player only (or the time it let pass).
    if matches!(class, Class::Emevd | Class::Talk)
        && let Some(thing) = own_thing(id)
    {
        if capped(&OWN_FLAG_LOGS, 20) {
            log::info!("flag_sync: {id} is a thing this player owns ({thing}) - not shared");
        }
        return;
    }
    let sync_kind = match class {
        Class::Grace => progress_kind::GRACE,
        // A door or lever only once this player has settled in the world: an instant join (no load) runs the
        // world's start-up events, which set every door's start state; shared, they shut the host's open doors
        // (2026-12-02 two-PC run: the door would not open on either game).
        Class::Object if settled_in_world() => KIND_OBJECT,
        Class::Object => return,
        Class::Boss => {
            boss_defeated();
            // Spec 09 decision 6: this game's own kill goes out as kind 68 too (its banner type and entity).
            crate::game_banner::own_boss_flag(id);
            KIND_BOSS
        }
        Class::Death => KIND_DEATH,
        _ if !transient && story_flag(id, class) => {
            if whose(id) == Some(Whose::Story) && capped(&STORY_RELEASE_LOGS, 60) {
                log::info!("flag_sync: story flag {id} (also a shop release) shared");
            }
            // Sent at the frame's end, as a step when it is part of one (offs of its group this frame or the last).
            let home = settled_in_world() && (keep_for_own_world(id) || (3_100..5_000).contains(&id));
            if npc_steps::step_on(id, false, home) {
                return;
            }
            KIND_STORY
        }
        // (The story arm above took the story case, so `story_ok` is false here. A shop mark of this player's own, 11109785, is
        // no map state either: spec 2026-12-28/13.)
        Class::Emevd
            if !own_shop_flag(id)
                && matches!(
                    emevd_share(
                        id,
                        false,
                        transient,
                        settled_in_world(),
                        crate::solo_rules::live_world_flags(),
                        switch_on(Live::MapFlagsOnly)
                    ),
                    Share::World
                ) =>
        {
            // A map block's event flag: shared only once it has stayed on (see world_flags_tick); a step it makes waits
            // with it.
            npc_steps::step_on(id, true, false);
            let _ = with_learned(|l| l.settling.insert(id, std::time::Instant::now()));
            return;
        }
        // A flag under 8 digits the story arm refused (per-player shop flags, personal groups, or any such flag while
        // `story_flags` is off) is not a map flag: it stays this player's own (live switch `map_flags_only`; 2026-12-04:
        // the host's key-item flags 710000 / 710920 / 710820 landed in the guest's own save as "map block flags").
        Class::Emevd
            if id < 10_000_000
                && !transient
                && settled_in_world()
                && crate::solo_rules::live_world_flags()
                && switch_on(Live::MapFlagsOnly) =>
        {
            if capped(&OWN_FLAG_LOGS, 20) {
                log::info!("flag_sync: flag {id} on stays this player's own (not a map flag, not a shared story flag)");
            }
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
///
/// One owner-approved exception (2026-12-06, "the guest accepting melinas offer themselves, should accept it for the host
/// as well"; live switch `melina_share_guest_first`): a guest's own acceptance of Melina's offer carries 951 / 953 to the
/// host inside its Melina bundle (progress kind 35, melina_share.rs), for the bundle's listed ids only; as a story flag
/// (kind 8 / 9) they still never reach the host ([`host_refuses_story`]).
///
/// The "seen" flag of the other scene a guest has for itself (event 3041, docs/plans/2026-12-28/07) stays its own the same way:
/// the host gets that scene at its own rest.
fn guest_story_choice(id: u32) -> bool {
    (id < 1_000 || id == unseamless_core::own_scene::SEEN_FLAG) && world_type() != 0 && crate::solo_rules::live_story_choices()
}

/// A host never takes a main-story flag from a guest (an older guest build may still send one), nor the trip flag of one
/// world (11109786, spec 2026-12-07c/07 decision 10: build 23 guests send it).
fn host_refuses_story(kind: u8, id: u32, lobby: Option<LobbyState>) -> bool {
    let story = matches!(kind, KIND_STORY | KIND_STORY_OFF);
    (story && id < 1_000 && lobby == Some(LobbyState::Host) && crate::solo_rules::live_story_choices())
        || (story && lobby == Some(LobbyState::Host) && roundtable::never_shared(id) && crate::solo_rules::live_roundtable_trip())
}

/// The trip flag of one world arrives (any game): refused, one line each (spec 2026-12-07c/07 decision 10).
fn trip_flag_refused(kind: u8, id: u32) -> bool {
    matches!(kind, KIND_STORY | KIND_STORY_OFF) && roundtable::never_shared(id) && crate::solo_rules::live_roundtable_trip()
}

/// A guest's yes to Melina's Roundtable offer (from the flag setter, before its early returns): queued for travel's
/// tick when this talk set it, in another's world, in a session, `roundtable_trip` on.
fn roundtable_yes(r: &Registers, id: u32) {
    let kind = peek::<u8>(r.r9 as usize);
    if !roundtable::trip_flag(id, true, kind == 3) || !crate::solo_rules::live_roundtable_trip() {
        return;
    }
    let world = world_type();
    if world == 0 || !in_session() {
        return;
    }
    crate::travel::queue_roundtable_trip(id, world);
}

/// This game's own load into the Roundtable Hold is the one it is settling from (the player's block now).
fn just_loaded_into_roundtable() -> bool {
    crate::boss_rules::own_block() == Some(roundtable::ROUNDTABLE_BLOCK)
}

/// How long this game's player has been in the world since its last load or world reset (None: not in it).
fn since_active() -> Option<std::time::Duration> {
    ACTIVE_SINCE.lock().ok().and_then(|s| *s).map(|t| t.elapsed())
}

static TRIP_FLAG_LOGS: AtomicU32 = AtomicU32::new(0);
static SETTLE_HELD_LOGS: AtomicU32 = AtomicU32::new(0);

static CHOICES_KEPT: AtomicU32 = AtomicU32::new(0);

/// Whether a flag set while this game is in another's world lives only in that world's flag set, so it must be
/// written into this game's own world too ([`home_write`]). Static analysis of 2.7.2.0 (docs/PORT-2.7.2.0.md items 54, 65): the flag
/// store divides an id by 1000 into a group; flag world mode 1 (a guest in a Remote world, `0x1405D20C0` ->
/// `0x1405D1AF0`) points groups 0-5, 9, 90..99 and the map-block flags (8- and 10-digit ids) at per-world buffers
/// (flagman+0x158, dropped at home), but sets groups 6-8 and 60..89 (every site-of-grace flag) back to the guest's
/// own save, which a write then reaches directly. (Item 54 queued 60,000-89,999 too, on a wrong reading; harmless.)
///
/// The same reading (graces-map research) puts the story groups 0-5 and 9 (ids 0-5,999 and 9,000-9,999) in the
/// per-world set too: story steps made in a session never reached the guest's own save. They are written home at once
/// now ([`home_write`]; there is no queue any more), except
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
    // The helper's thank-you after a boss is not this co-op's (spec 2026-12-28/02 decision 5): a guest gets the host's
    // reward, through its copy.
    if !APPLYING.load(Ordering::Relaxed)
        && catch_unwind(|| {
            let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(BASE.load(Ordering::Relaxed)) } else { 0 };
            crate::leave_lock::role_reward(lot, caller, lobby() == Some(LobbyState::Client) || world_type() != 0)
        })
        .unwrap_or(false)
    {
        return 0;
    }
    if !APPLYING.load(Ordering::Relaxed)
        && crate::solo_rules::live_items_both()
        && catch_unwind(|| crate::items_both::award_is_double(lot)).unwrap_or(false)
    {
        // A guest whose own save already has Melina's whistle: its talk's award is skipped here, before the share after
        // the original, but it is still this guest's acceptance in another's world (live switch
        // `melina_share_guest_first`, guest-first review). Only Melina's lot reads the caller.
        if lot == unseamless_core::melina::MELINA_LOT {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(BASE.load(Ordering::Relaxed)) } else { 0 };
                melina_share::award_skipped(lot, caller);
            }));
        }
        // Spec 2026-12-28/11: this player has it, the others may not (the host is elsewhere, or never took it).
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(BASE.load(Ordering::Relaxed)) } else { 0 };
            if caller == RET_EMEVD_AWARD && in_session() && crate::solo_rules::live_flag_sync() {
                crate::items_both::event_lot_skipped(lot);
            }
        }));
        return 0;
    }
    // The grace talk in this game's own world never gives Melina's whistle a second time once a bundle's take gave it
    // one (live switch `melina_share_guest_first`; a guest in another's world has the guard above). The caller is the
    // return address at entry.
    if !APPLYING.load(Ordering::Relaxed)
        && catch_unwind(|| {
            let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(BASE.load(Ordering::Relaxed)) } else { 0 };
            melina_share::talk_award_is_double(lot, caller)
        })
        .unwrap_or(false)
    {
        return 0;
    }
    let bypass = catch_unwind(ghost_bypass).unwrap_or(None);
    // The item dialog before and after this award (live switch `item_dialog_watch`, log only; PORT item 131).
    let probe = catch_unwind(crate::item_popup::award_start).unwrap_or(None);
    let ret = call_original(r, ori);
    if let Some((type_at, own)) = bypass {
        // SAFETY: the same live PlayerGameData field read and cleared just before the call (game thread).
        unsafe { (type_at as *mut i32).write_volatile(own) };
    }
    if let Some(probe) = probe {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            // Spec 2026-12-08/14 decision 4: the absolute return address and the entry stack (item_popup names the module).
            let ret = if r.rsp != 0 { peek::<usize>(r.rsp as usize) } else { 0 };
            probe.end(lot, r.r8 as u32, r.r9 as u32, ret, r.rsp as usize);
        }));
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if APPLYING.load(Ordering::Relaxed) || !in_session() || !crate::solo_rules::live_flag_sync() {
            return;
        }
        let base = BASE.load(Ordering::Relaxed);
        let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(base) } else { 0 };
        if caller == RET_TALK_GIVE_ITEM {
            // Melina's whistle (live switch `melina_share`): the host's acceptance goes whole as one bundle, and build 21's
            // copy follows it; a guest's own acceptance sends nothing.
            if melina_share::on_award(lot) {
                return;
            }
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

/// The flag manager (world_mirror.rs), or 0.
pub(crate) fn flag_manager() -> usize {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 { 0 } else { peek::<usize>(base + FLAG_MAN_OFFSET) }
}

/// The world mirror's write (world_mirror.rs): [`set_flag_quiet`] (no after_set, no home write, no packet), only in flag
/// world mode 1 and only when the flag's group node is one of the flag manager's per-world buffers (never the own save,
/// never grace_map's overlay). Returns whether it wrote.
pub(crate) fn set_flag_quiet_view(id: u32, on: bool) -> bool {
    crate::world_mirror::writable_here(id / 1000) && set_flag_quiet(id, on)
}

/// temp_life.rs' write of a map's temporary flag: quiet (no packet, nothing reported), and for the digits a guest reads
/// from its view of the host's world only when the group is such a view. Returns whether it wrote.
pub(crate) fn set_temp(id: u32, on: bool) -> bool {
    if unseamless_core::temp_flags::VIEW_DIGITS.contains(&(id / 1000 % 10)) && !crate::world_mirror::writable_here(id / 1000) {
        return false;
    }
    temp_write(id, on);
    true
}

/// An item-lot pickup, a hand-in or a shop flag that is each player's own (unknown tables: treated as one).
pub(crate) fn loot_or_shop(id: u32) -> bool {
    let kept = crate::solo_rules::live_story_flags_kept();
    with_tables(|t| t.loot.contains(&id) || whose_in(t, id, kept).is_own()).unwrap_or(true)
}

/// A flag this guest keeps its own (world_mirror.rs never mirrors it): Melina's acceptance and grace talk flags
/// (melina_share), the main story's choices ([`guest_story_choice`]), ending requests, its own "entered the boss fight"
/// (fight_mark), the time it let pass at a grace and the grace it sits at ([`own_thing`], [`step_script_word`]). A restart flag is
/// mirrored: the host's "off" lets this game's scripts ask again.
pub(crate) fn mirror_kept(id: u32) -> bool {
    melina_share::mirror_keeps(id)
        || crate::ending::is_request(id)
        || guest_story_choice(id)
        || crate::fight_mark::own_flag(id)
        || own_thing(id).is_some()
        || (story_class::for_step_scripts(id) && !story_class::restart_flag(id) && crate::solo_rules::live_story_flags_kept())
}

/// Write a flag into this game (the game's own setter, tagged as ours).
fn set_flag(id: u32) -> bool {
    set_flag_to(id, true)
}

/// Write a flag on or off in this game (the game's own setter, tagged as ours).
fn set_flag_to(id: u32, on: bool) -> bool {
    set_flag_raw(id, on, 1)
}

/// The same write with the setter's 5th argument 0, the shape the game's own flag-packet receiver uses
/// (`0x1405D3720`): the bit is written, nothing is appended to the flag manager's list of changes to send (`+0xC0`),
/// nothing is sent. Static, 2.7.2.0: the setter never calls the packet sender itself and appends to that list only
/// with a non-zero 5th argument. `APPLYING` is set as for every write of ours, so the hook reports nothing back and
/// counts no local change.
fn set_flag_quiet(id: u32, on: bool) -> bool {
    set_flag_raw(id, on, 0)
}

fn set_flag_raw(id: u32, on: bool, log: u8) -> bool {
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
            man, &id_slot, u8::from(on), &tag, log, 0,
        );
    }
    APPLYING.store(false, Ordering::Relaxed);
    true
}

/// A grace's place name, or "a site of grace ({flag})" (the grace texts and the banner lines).
pub(crate) fn grace_place(flag: u32) -> String {
    let name = with_tables(|t| t.graces.get(&flag).copied()).flatten().and_then(place_name);
    name.unwrap_or_else(|| format!("a site of grace ({flag})"))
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

/// Per frame on the game thread: apply what the other games reported, the held flags' asks, a followed reset's ask and
/// watch, and the first-frame-at-home checks.
pub fn tick() {
    if !ARMED.load(Ordering::Relaxed) {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        npc_steps::tick();
        handins::tick();
        let events = crate::progress::take_received();
        let lobby = lobby();
        session_edge(lobby);
        for e in events {
            apply(&e, lobby);
        }
        held_tick(lobby);
        reset_tick(lobby);
        own_world_tick(lobby);
        own_hand_ins::tick(lobby);
        story_repair::tick(lobby);
        era_tick();
        track_load();
        world_flags_tick();
        melina_share::tick();
        home_pending::tick();
    }));
}

/// Map block event flags that stayed on for [`WORLD_SETTLE`] (and never turned on twice) are shared, and written into
/// a guest's own world. Outside a session the entries wait: `session_over` names and drops them (nothing younger than
/// the settle time is ever carried).
fn world_flags_tick() {
    if !in_session() {
        return;
    }
    let kept = crate::solo_rules::live_story_flags_kept();
    let due: Vec<u32> = with_learned(|l| {
        let due: Vec<u32> = l.settling.iter().filter(|(_, t)| !still_settling(t.elapsed())).map(|(id, _)| *id).collect();
        for id in &due {
            l.settling.remove(id);
        }
        due.into_iter().filter(|id| !listed(l, *id, kept)).collect()
    })
    .unwrap_or_default();
    if due.is_empty() || !crate::solo_rules::live_world_flags() {
        return;
    }
    let net_home = switch_on(Live::NetFlagsHome);
    for id in due {
        let step = npc_steps::settled(id);
        // Before 2026-12-04 a flag the game's own sync had written once was skipped here for the whole run; the same id
        // is set by networked and plain script sites, so that dropped real changes (only with the switch off now).
        if !net_home && game_syncs(id) {
            continue;
        }
        share_settled(id, step);
    }
}

/// A map flag that is no longer waiting goes to the other players (with its NPC step, if it was a part of one), if it is still on.
fn share_settled(id: u32, step: Option<npc_steps::Step>) {
    let (send, home) = settled_actions(flag_value(id) == Some(true), true, world_type() != 0);
    if let Some(step) = step {
        if send {
            npc_steps::send_settled(step);
        }
        return;
    }
    if send {
        crate::progress::report(KIND_WORLD, id, own_name());
    }
    // A guest's own change to the host's world: keep it for its own world too.
    if home {
        home_write(id, true);
    }
}

/// The flags a script on this guest turned on for a deed whose reward it is about to give (docs/plans/2026-12-28/11 decision 3):
/// one that still waits to settle goes now, so that a host that comes here finds the enemy dead. Returns the ones that went.
/// (A boss's flag went at once already; a learned temporary one is not sent, as at the end of its wait.)
pub(crate) fn deed_flags_now(ids: &[u32]) -> Vec<u32> {
    if !in_session() || !crate::solo_rules::live_world_flags() {
        return Vec::new();
    }
    let kept = crate::solo_rules::live_story_flags_kept();
    let waiting: Vec<u32> = with_learned(|l| {
        let waits = |id: &u32| l.settling.contains_key(id) && !listed(l, *id, kept);
        let ids: Vec<u32> = ids.iter().copied().filter(waits).collect();
        for id in &ids {
            l.settling.remove(id);
        }
        ids
    })
    .unwrap_or_default();
    for id in &waiting {
        share_settled(*id, npc_steps::settled(*id));
    }
    waiting
}

fn apply(e: &crate::progress::ProgressEvent, lobby: Option<LobbyState>) {
    if !matches!(lobby, Some(LobbyState::Host | LobbyState::Client)) {
        return;
    }
    // Melina's acceptance bundle, and the grace conversation flags (live switch `melina_share`, melina_share.rs).
    if melina_share::on_event(e, lobby) {
        return;
    }
    if trip_flag_refused(e.kind, e.id) {
        log::info!("flag_sync: trip flag {} from {} refused", e.id, e.who);
        return;
    }
    if host_refuses_story(e.kind, e.id, lobby) {
        log::info!("flag_sync: story flag {} from {} not applied — the main story goes host -> guest only", e.id, e.who);
        return;
    }
    // Another player's own "entered the boss fight" (an older build shares it, docs/plans/2026-12-28/06): not this player's.
    if matches!(e.kind, KIND_WORLD | KIND_STORY_OFF) && crate::fight_mark::own_flag(e.id) {
        log::info!("flag_sync: entered flag {} from another player refused - each game sets its own", e.id);
        return;
    }
    // A flag that is each player's own, sent as a story or map flag (an older build's map-flag arm had no id test).
    if matches!(e.kind, KIND_STORY | KIND_STORY_OFF | KIND_WORLD)
        && switch_on(Live::MapFlagsOnly)
        && let Some(why) = refuses_misfiled(e.kind, e.id, crate::solo_feel::personal_flag(e.id), own_thing(e.id), whose(e.id))
    {
        if capped(&MISFILED_LOGS, 40) {
            log::info!("flag_sync: {} flag {} from {} refused — {why}", kind_name(e.kind), e.id, e.who);
        }
        return;
    }
    if step_script_word(e, lobby) {
        return;
    }
    // A temporary flag of a map this guest has not loaded, while the host is in that map (spec 2026-12-28/03): neither
    // here nor in the own world.
    if matches!(e.kind, KIND_OBJECT | KIND_BOSS | KIND_DEATH | KIND_WORLD) && lobby == Some(LobbyState::Client) && crate::temp_life::refuse(e.id) {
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
            // docs/plans/2026-12-08/09-the-games-own-banners.md (owner ruling R2, live switch `grace_banner_near`): the
            // game's own banner for a near player, our text for a far one, nothing when this player had its own banner
            // or the grace was lit here before; decided 0.5 s later on game_banner's tick. Off: build 24's rule.
            if crate::solo_rules::live_grace_banner_near() {
                crate::game_banner::queue_grace(e.id, e.from, &e.who, already);
            } else if !already {
                notice(format!("{} discovered {}", e.who, grace_place(e.id)));
            }
        }
        // A flag this game changed in the last 90 s: no longer dropped (live switch `held_flags`); the two 90 s arms
        // further down (this kind's and the story off's) are reached only with the switch off.
        KIND_OBJECT | KIND_STORY | KIND_WORLD | KIND_STORY_OFF if switch_on(Live::HeldFlags) && changed_here_lately(e.id) => {
            held_arrival(e)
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
            if e.kind == KIND_OBJECT && crate::solo_rules::live_objact_watch() {
                let since = OBJECT_SETS.try_lock().ok().and_then(|s| s.as_ref().and_then(|m| m.get(&e.id).map(|t| t.elapsed())));
                if object_use_missing(since)
                    && crate::door_watch::take_line(&OBJECT_ALONE_LOGS, 100, "flag_sync: object flags applied without a door use")
                {
                    log::info!(
                        "flag_sync: object flag {} applied without this game's own door use arriving (the door here may stay shut, and a later press would turn the flag off on both games); it read {} here (L{})",
                        e.id,
                        match flag_value(e.id) {
                            Some(true) => "on",
                            Some(false) => "off",
                            None => "?",
                        },
                        crate::world_load::seq()
                    );
                }
            }
            if flag_value(e.id) != Some(true) {
                set_flag(e.id);
                if let Ok(mut m) = LAST_APPLIED.lock() {
                    m.get_or_insert_with(HashMap::new).insert(e.from, std::time::Instant::now());
                }
            }
            if keep_for_own_world(e.id) {
                home_write(e.id, true);
            }
            // Owner ruling R3 (docs/plans/2026-12-08/09-the-games-own-banners.md, no switch): no text of ours for a boss
            // on any path; the game's own felled banner covers it (game_banner.rs gives it to a player whose game did
            // not show it).
            if e.kind == KIND_BOSS {
                boss_defeated();
                log::info!(
                    "flag_sync: {}'s boss flag {} applied (the game's banner covers it)",
                    unseamless_core::diagnostics::peer_tag(e.from),
                    e.id
                );
            }
            log::info!("flag_sync: applied {} flag {} from {}", kind_name(e.kind), e.id, e.who);
        }
        // A copy of a lot this save already has is not given again (live switch `melina_share`).
        KIND_GIFT if melina_share::gift_already_here(e.id, e.from) => {}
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
        // Melina at a grace on both screens (spec 2026-12-07c/07): build 23 logs these as unknown and ignores them; her
        // animation changes (docs/plans/2026-12-09b/13, kind 75): build 26 logs them as unknown and ignores them.
        crate::melina_mirror::KIND_MELINA_SHOW | crate::melina_mirror::KIND_MELINA_HIDE | crate::melina_mirror::KIND_MELINA_ANIM => {
            crate::melina_mirror::on_progress(e.kind, e.from, &e.who)
        }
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
        crate::solo_rules::KIND_OWNERS_PLEASE => crate::solo_rules::owners_requested(e.from, e.id),
        crate::show_players::KIND_LOADED => {
            crate::show_players::on_loaded(e.from, e.id);
            crate::spirit_share::member_loaded();
            crate::net_watch::partner_loaded(e.from);
        }
        // Another game's load started (2026-12-05 spec 05 item 2): the network period keeps 33 ms until its word above.
        crate::net_watch::KIND_LOADING => crate::net_watch::partner_loading(e.from),
        // The side-channel clock (docs/plans/2026-12-06/04-smooth-partner-movement.md B2): a ping is answered at once; a
        // pong is used only by the game that pinged.
        crate::net_watch::KIND_TIME_PING => crate::net_watch::on_time_ping(e.from, e.id, &e.who),
        crate::net_watch::KIND_TIME_PONG => crate::net_watch::on_time_pong(e.from, e.id, &e.who),
        // The host's own cutscene ended (docs/plans/2026-12-05b/01-cutscene-end-black-screen.md): a guest's end wait
        // that holds only on the end-of-scene time/lighting is closed 1 s after it (R1).
        crate::cutscene_watch::KIND_SCENE_END => crate::cutscene_watch::on_host_scene_end(lobby),
        // A guest's scene still busy after the host's ended (docs/plans/2026-12-09b/06 decision 3): the host pauses its
        // forced enemy sync (live switch `scene_busy_pause`).
        crate::cutscene_watch::KIND_SCENE_BUSY => crate::cutscene_watch::on_scene_busy(e.from, e.id, lobby),
        // docs/plans/2026-12-09b/11 (append-only, kinds 70-71): a guest's rest at one of Melina's first-meeting graces,
        // (a build 27 guest asks; docs/plans/2026-12-28/07 needs no answer, so one meant for such a guest ends here).
        crate::solo_rules::KIND_REST_STORY => crate::solo_rules::on_rest_story(e.from, e.id, &e.who),
        crate::solo_rules::KIND_REST_STORY_ANSWER => {}
        crate::instant_join::KIND_REST => crate::instant_join::on_rest(&e.who),
        crate::ending::KIND_ENDING => crate::ending::on_host_ending(e.id, &e.who),
        crate::grace_map::KIND_GRACE_MAP => crate::grace_map::on_host_group(e.id, &e.who),
        crate::items_both::KIND_TREASURE | crate::items_both::KIND_EVENT_LOT => crate::items_both::on_progress(e.kind, e.id, &e.who),
        crate::spectate_hud::KIND_VITALS => crate::spectate_hud::on_vitals(e.from, &e.who),
        crate::spectate_hud::KIND_WATCHING => crate::spectate_hud::on_watching(e.from),
        crate::spectate_items::KIND_ITEMS => crate::spectate_items::on_items(e.from, &e.who),
        crate::spectate_items::KIND_SKILL => crate::spectate_items::on_skill(e.from, &e.who),
        // docs/plans/2026-12-09b/16 (append-only, kind 76): another game's pouch (live switch `spectate_pouch`).
        crate::spectate_items::KIND_POUCH => crate::spectate_items::on_pouch(e.from, &e.who),
        crate::respawn_target::KIND_SPOT => crate::respawn_target::on_spot(e.from, &e.who),
        // Answering reads flags only and does not look at this game's switches; taking an answer needs the entry that
        // only a switched-on game creates.
        KIND_FLAG_ASK => held_asked(e, lobby),
        KIND_FLAG_IS => held_answered(e),
        KIND_TEMP_ASK => temp_asked(e, lobby),
        KIND_TEMP_IS => temp_answered(e, lobby),
        // docs/plans/2026-12-07c/05-boss-wipe-and-grace.md (append-only): the host's "death reset pending" after a wipe.
        crate::boss_rules::KIND_DEATH_RESET => crate::boss_rules::on_death_reset_pending(&e.who),
        crate::world_mirror::KIND_MIRROR_ASK | crate::world_mirror::KIND_MIRROR_IS | crate::world_mirror::KIND_PRESENCE => {
            crate::world_mirror::on_progress(e, lobby)
        }
        // Gold summon signs for the guest (docs/plans/2026-12-07c/10-gold-signs-for-the-guest.md, kinds 57-61): the
        // host's verdicts and a guest's ask, a guest's touch, the host's answer, a field sign placed or deleted.
        crate::sign_watch::KIND_SIGN_SHOWN
        | crate::sign_watch::KIND_SIGN_SUMMON
        | crate::sign_watch::KIND_SIGN_RESULT
        | crate::sign_watch::KIND_SIGN_PLACED
        | crate::sign_watch::KIND_SIGN_GONE
        // docs/plans/2026-12-09/07 (append-only, kinds 73-74): the host's sign availability, a guest's area word.
        | crate::sign_watch::KIND_SIGN_AVAILABLE
        | crate::sign_watch::KIND_REGION_IN => crate::sign_watch::on_progress(e, lobby),
        // Another game's combat hello (docs/plans/2026-12-07/02-combat-capabilities.md): what it can do.
        crate::combat_caps::KIND_COMBAT_HELLO => crate::combat_caps::on_hello(e.from, &e.who),
        // A parry claim word (or a riposte word) and an owner's answer word, log only
        // (docs/plans/2026-12-07/04-parry-claims-dry-run.md).
        crate::claim_watch::KIND_PARRY_CLAIM => crate::claim_watch::on_claim_word(e.from, &e.who),
        crate::claim_watch::KIND_PARRY_ANSWER => crate::claim_watch::on_answer_word(e.from, &e.who),
        // A boss intro by its walker (docs/plans/2026-12-08/04, kinds 62-66): the host's notice, a walker's skip and its
        // scene's phases, the host's boss-start list, the far fight's word (reserved, logged).
        crate::boss_intro::KIND_INTRO_NOTICE
        | crate::boss_intro::KIND_SCENE_SKIP
        | crate::boss_intro::KIND_SCENE_PHASE
        | crate::boss_intro::KIND_BOSS_STARTS
        | crate::boss_intro::KIND_FAR_FIGHT => crate::boss_intro::on_progress(e.from, e.kind, e.id, &e.who),
        // docs/plans/2026-12-08/06-spirit-ashes-in-co-op.md (append-only, kind 67): a member has room for a create of
        // this game's spirit that it dropped: that one create is sent again (id = its handle folded).
        crate::spirit_share::KIND_SPIRIT_ROOM => crate::spirit_share::on_room(e.id),
        // docs/plans/2026-12-09b/12 (append-only, kind 78): another game's own copy of its spirit create record (the
        // fallback create when this game's 0x4E reader drops it; live switch `spirit_create_any_block`).
        crate::spirit_share::KIND_SPIRIT_RECORD => crate::spirit_share::on_record(e.from, &e.who),
        // Spec 06 after its review (append-only, kind 69): the host's spirit slot for one guest.
        crate::features::summons::KIND_SPIRIT_SLOT => crate::features::summons::on_slot(e.id, &e.who),
        // docs/plans/2026-12-28/04 (kind 72, retired): an older guest's distance start word; this game reads its copy itself.
        crate::progress::KIND_DISTANCE_START_RETIRED => {}
        // Another game's own boss kill: its felled banner type for a player here that was not near (spec
        // 2026-12-08/09 decision 6).
        crate::game_banner::KIND_BOSS_BANNER => crate::game_banner::on_kill_word(e.from, e.id, &e.who),
        // A kind this build does not know (a newer build's): ignored, a few lines per kind and session (review of build
        // 24: a newer host's keepalives arrive every second).
        other => {
            let lines = &UNKNOWN_KIND_LINES[usize::from(other)];
            if crate::door_watch::cap_open(lines, UNKNOWN_KIND_MAX)
                && crate::door_watch::take_line(lines, UNKNOWN_KIND_MAX, &format!("flag_sync: unknown progress kind {other}"))
            {
                log::warn!("flag_sync: unknown progress kind {other} from {}", e.who);
            }
        }
    }
}

/// Lines a session per unknown progress kind (the first few name it; the cap line says the rest are not logged).
const UNKNOWN_KIND_MAX: u32 = 3;
static UNKNOWN_KIND_LINES: [AtomicU32; 256] = [const { AtomicU32::new(0) }; 256];

fn kind_name(kind: u8) -> &'static str {
    match kind {
        KIND_OBJECT => "object",
        KIND_BOSS => "boss",
        KIND_DEATH => "death",
        KIND_STORY => "story/quest",
        KIND_STORY_OFF => "story/quest off",
        KIND_WORLD => "map block",
        KIND_GRACE_OFF => "grace off",
        crate::spectate_items::KIND_POUCH => "pouch",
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

/// Whether a flag can never reach this character's own save from another's world because [`home_write`] is switched off
/// (live switch `world_changes`). The own save then says nothing about what was taken as a guest (items_both.rs keeps
/// its ledger as the test for such a flag). Not the grace groups 60-89: those are the own save already.
pub(crate) fn home_writes_off(id: u32) -> bool {
    home_writable(id) && !crate::solo_rules::live_world_changes()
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
pub(crate) fn home_write(id: u32, on: bool) -> bool {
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
    // The persistence proof: every own-save write that read back, temp map flags left out (a load clears those).
    if ok && !reset_cleared(id) {
        proof_note(id, on);
        // docs/plans/2026-12-08/11: kept until a save has it, and the save asked for (live switch `coop_write_saves`).
        home_pending::note_write(id, on);
    }
    // The temp ones turned on are remembered instead, and read back once this game is home (log only).
    if ok && on && reset_cleared(id) {
        home_temp_note(id);
    }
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

/// The own-world queue file older builds (before 2026-12-03's immediate writes) kept; set aside, never written.
fn pending_file() -> Option<std::path::PathBuf> {
    Some(crate::logger::active_log_dir()?.parent()?.join("pending-world-flags.txt"))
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

/// The own-world queue file of builds before 2026-12-03 (`pending-world-flags.txt`): never written into a character.
/// Test 3 (2026-12-04): its lines carried no character name ("whoever comes home first"), so a brand-new character took
/// 26 world flags of an old test character at its first load (a Chapel door open only for it, story flags 100/101).
/// Every build since writes own-world flags at once ([`home_write`]), so nothing is lost: the file is renamed
/// `pending-world-flags.retired.txt` (kept, not deleted) the first time it is seen. Nothing is written into a save.
fn retire_old_queue(when: &str) {
    let Some(path) = pending_file() else {
        return;
    };
    if !path.exists() {
        return;
    }
    let retired = path.with_file_name("pending-world-flags.retired.txt");
    let lines = std::fs::read_to_string(&path).map(|t| t.lines().filter(|l| !l.trim().is_empty()).count()).unwrap_or(0);
    match std::fs::rename(&path, &retired) {
        Ok(()) => log::info!(
            "flag_sync: home ({when}) — the old own-world queue of an earlier build ({lines} lines) was set aside as {} and not written into this character",
            retired.display()
        ),
        Err(e) => {
            log::warn!("flag_sync: home ({when}) — could not set the old own-world queue aside ({e}); it is not written either")
        }
    }
}

/// The home load's group-index rebuild `0x1405D0610(flagman)` (prologue 18 bytes, no relative instruction). Its
/// callers are the MoveMapStep constructor `0x140AF40A0` only: the own-world path (return `0x140AF4910`, right after
/// `0x1405D20C0(fm, 0)` pointed every group back at this character's save and `0x1405D0920` freed the host-world
/// copy) and the join path (`0x140AF49E4`). The map's event scripts start later in the load, so what is read here is
/// the save as the load made it, before any script of the map ran (docs/WORLD-CHANGES-PLAN.md fix 4; nothing is
/// written here any more); the join path calls the game's setter at the same point for flag 2052 (`0x140AF4AB8`).
const GROUP_REBUILD_OFFSET: usize = 0x1_405d_0610 - 0x1_4000_0000;
const GROUP_REBUILD_PROLOGUE: [u8; 18] =
    [0x48, 0x8B, 0xC4, 0x55, 0x57, 0x41, 0x54, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8B, 0xEC, 0x48, 0x83, 0xEC, 0x50];
const RET_GROUP_REBUILD_OWN: usize = 0xAF_4910;

fn gate_group_rebuild(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let caller = if r.rsp != 0 { peek::<usize>(r.rsp as usize).wrapping_sub(BASE.load(Ordering::Relaxed)) } else { 0 };
    let ret = call_original(r, ori);
    // Nothing is written here any more: an older build's queue file is set aside, and the co-op writes of an earlier
    // run are checked against the save as the load made it, before any script of the map ran (the proof).
    if caller == RET_GROUP_REBUILD_OWN && world_type() == 0 {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            if crate::solo_rules::live_world_changes() {
                retire_old_queue("in the load, before the map's scripts");
            }
            proof_check("in the load");
            home_pending::first_load("in the load, before the map's scripts");
        }));
    }
    ret as usize
}

fn install_home_write(base: usize) {
    let site = base + GROUP_REBUILD_OFFSET;
    if !code_reads(site, &GROUP_REBUILD_PROLOGUE) {
        log::warn!("flag_sync: the flag group rebuild at {site:#x} moved; both happen after the load only");
        return;
    }
    // SAFETY: a byte-verified function entry (rcx = flagman, no stack arguments); the body forwards to the original.
    match unsafe { crate::hook::place_retn("flag_sync: GROUP_REBUILD_OFFSET", site, gate_group_rebuild, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            log::info!(
                "flag_sync: flag group rebuild hooked at {site:#x} (the old queue is set aside and the co-op writes are checked in the load)"
            );
        }
        Err(e) => log::error!("flag_sync: hooking the flag group rebuild failed: {e:?}"),
    }
}

/// The load (`world_load::seq`) at which this game last caught its own world up.
static HOME_LOAD: AtomicU32 = AtomicU32::new(0);

/// Back in its own world (no session, world type 0, in game), once per load: what the load's hook could not do (the
/// fallback for a hook that fired before the character name was readable), and the proof file's "went home" marker.
fn own_world_tick(lobby: Option<LobbyState>) {
    // In another's world: how many loads have started so far (the temp flags' read back tells a load from a return in
    // place by it).
    if world_type() != 0 {
        AWAY_LOADS.store(crate::join_speed::loads(), Ordering::Relaxed);
    }
    let home = lobby == Some(LobbyState::None)
        && world_type() == 0
        && crate::sdk::with_active_main_player(|_| ()).is_some();
    // The moment its own world finished loading (world_load), not a timer.
    let load = crate::world_load::seq();
    if !home || HOME_LOAD.swap(load, Ordering::Relaxed) == load {
        return;
    }
    retire_old_queue("after the load");
    proof_check("after the load, its scripts may have run");
    home_pending::first_load("after the load, its scripts may have run");
    // The temp map flags the last session wrote home: read once after the first load at home (log only).
    home_temp_read(HomeRead::FirstFrame { loaded: crate::join_speed::loads() != AWAY_LOADS.load(Ordering::Relaxed) });
    // This run's co-op writes so far were made before coming home: a later process must not judge "a save made in
    // another's world" by them.
    let name = own_name();
    let dirty = PROOF_DIRTY.lock().ok().is_some_and(|mut d| d.as_mut().is_some_and(|s| s.remove(&name)));
    if dirty {
        proof_append(&name, 0, "h");
    }
}

// ---- World state drift (2026-12-04, docs/plans/2026-12-04/02-world-state-drift.md) ----------------------------------
//
// Locks: no lock is held across a game call. `set_flag_to` / `set_flag_quiet` / `home_write` re-enter the setter hook
// on the same thread, and that hook locks `TEMP` (not re-entrant): everything below locks, copies out what it needs,
// unlocks, calls the game, and locks again to store the result. A lock that cannot be taken means "skip this step".
// All of this state is written on the game thread, except `TEMP` (any thread, under its lock) and the atomics.

fn switch_on(which: Live) -> bool {
    crate::solo_rules::live(which)
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn on_off_or(state: Option<bool>) -> &'static str {
    state.map_or("?", on_off)
}

/// One more line of a "first N" log cap.
fn capped(logs: &AtomicU32, max: u32) -> bool {
    logs.fetch_add(1, Ordering::Relaxed) < max
}

static HELD_AGREE_LOGS: AtomicU32 = AtomicU32::new(0);
static HELD_OWN_LOGS: AtomicU32 = AtomicU32::new(0);
static HELD_ASK_LOGS: AtomicU32 = AtomicU32::new(0);
static HELD_UNREAD_LOGS: AtomicU32 = AtomicU32::new(0);
static HELD_OUTCOME_LOGS: AtomicU32 = AtomicU32::new(0);
static MISFILED_LOGS: AtomicU32 = AtomicU32::new(0);
static OWN_FLAG_LOGS: AtomicU32 = AtomicU32::new(0);
static STORY_RELEASE_LOGS: AtomicU32 = AtomicU32::new(0);
static SYNCED_ITEM_LOGS: AtomicU32 = AtomicU32::new(0);
static RESEND_LOGS: AtomicU32 = AtomicU32::new(0);
static PICKUP_LOGS: AtomicU32 = AtomicU32::new(0);

/// A flag another game shared that differs here only because of the game's own sync: its sender is asked.
struct HeldFlag {
    id: u32,
    /// The state the sender shared.
    want: bool,
    from: u64,
    who: String,
    due: std::time::Instant,
    tries: u8,
}
/// One entry per id (a new arrival for an id takes the entry over, whoever sent it).
static HELD: Mutex<Vec<HeldFlag>> = Mutex::new(Vec::new());
/// 0 agreed, 1 left own, 2 asked, 3 applied, 4 moved on, 5 no answer, 6 settled without an answer (agreed by itself,
/// this game's scripts set it since, or unreadable), 7 dropped at the end. Every asked entry ends in exactly one of 3-7.
static HELD_COUNTS: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];

/// A temp map flag seen in this session (see [`temp_note`]).
struct TempFlag {
    on_at: std::time::Instant,
    /// The last "on" that came from the other game.
    other_on_at: Option<std::time::Instant>,
    /// The last setter call for it by this game's own code, and that call's return rva.
    touched_at: Option<std::time::Instant>,
    touched_rva: usize,
}
/// Filled only in a session, at most [`TEMP_MAX`] ids; emptied by [`session_over`].
static TEMP: Mutex<Option<HashMap<u32, TempFlag>>> = Mutex::new(None);
static TEMP_FULL_LOGGED: AtomicBool = AtomicBool::new(false);

/// Flags with what each read (`None`: unreadable), in a fixed order.
type FlagSample = Vec<(u32, Option<bool>)>;

/// The 60 frames after a world reset: every change of a seen temp flag is logged with whether a setter call explains it.
struct ResetWatch {
    at: std::time::Instant,
    frames: u32,
    lines: u32,
    changes: u32,
    last: FlagSample,
    sampled: std::time::Instant,
}
static RESET_WATCH: Mutex<Option<ResetWatch>> = Mutex::new(None);
/// The sample [`before_world_reset`] took.
static RESET_BEFORE: Mutex<Option<FlagSample>> = Mutex::new(None);

/// A followed reset's question to the host (a newer followed reset replaces it).
struct ResetAsk {
    /// After the quiet clears.
    at: std::time::Instant,
    asked_at: std::time::Instant,
    tries: u8,
    pending: Vec<u32>,
}
static RESET_ASK: Mutex<Option<ResetAsk>> = Mutex::new(None);

/// [`pickup_kept`]'s own quiet write is running (the setter hook's item-flag tail and temp record stand back).
static PICKUP_WRITING: AtomicBool = AtomicBool::new(false);
/// [`temp_write`]'s quiet write is running: a temp flag takes the host's value after a followed reset. The setter
/// hook's item-flag tail stands back (should an item-lot flag ever have a temp id, the host's value is not this
/// character's pickup: not noted in its ledger, not written home). The temp record still counts it as an "on" from
/// the other game.
static TEMP_WRITING: AtomicBool = AtomicBool::new(false);
static WAS_IN_SESSION: AtomicBool = AtomicBool::new(false);
static OUT_TICKS: AtomicU32 = AtomicU32::new(0);
/// The call-site guard's verdicts (false until `install` checked them).
static RET_SITES_OK: AtomicBool = AtomicBool::new(false);
static RESEND_SITES_OK: AtomicBool = AtomicBool::new(false);
/// Character names whose proof was checked in this process.
static PROOF_CHECKED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
/// Names with a proof line appended since their last "went home" marker.
static PROOF_DIRTY: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// The setter's call sites the item-flag tail, the temp-flag record and the re-send line compare return addresses
/// against: each must read as "the 5 bytes before it are a direct call to the setter" (the test `npc_steps::install`
/// uses; no other game byte is stored). The four network-receive sites and the item award: the item-flag tail's two new
/// branches; the two networked event-script sets: the re-send line. A mismatch logs one line and that part runs as
/// before.
fn check_return_sites(base: usize) {
    let set = base + SET_FLAG_OFFSET;
    let calls = |ret: usize| crate::patch::call_target(base + ret - 5) == Some(set);
    let items = RET_NET_RECEIVED.iter().all(|ret| calls(*ret)) && calls(RET_ITEM_PICKUP);
    let resend = RET_EMEVD_NET.iter().all(|ret| calls(*ret));
    RET_SITES_OK.store(items, Ordering::Relaxed);
    RESEND_SITES_OK.store(resend, Ordering::Relaxed);
    if !items {
        log::warn!("flag_sync: the setter's network-receive / item-award call sites moved; item flags are noted as before");
    }
    if !resend {
        log::warn!("flag_sync: the event scripts' networked flag set calls moved; re-sends are not logged");
    }
    if !code_reads(base + EVENT_ENDED_CALL_OFFSET, &EVENT_ENDED_CALL_PROLOGUE) {
        log::warn!("flag_sync: the set of an ended event's flag moved; an NPC step script that ends may be told to the other players");
    }
    if items && resend {
        log::info!("flag_sync: the setter's 7 call sites read as expected (network receive x4, item award, networked event set x2)");
    }
}

/// Every setter call for a temp map flag in a session is recorded, changed or not (the setter hook, any thread; only
/// the `TEMP` lock, nothing called while it is held): when it was last set on, whether that came from the other game
/// (the game's network receive, or this module applying a message or the host's answer), and when this game's own code
/// last touched it. A followed world reset reads this record.
fn temp_note(id: u32, on: bool, caller: usize, applying: bool, home: bool) {
    if !reset_cleared(id) || home || !ARMED.load(Ordering::Relaxed) || !in_session() {
        return;
    }
    let now = std::time::Instant::now();
    let from_other = RET_NET_RECEIVED.contains(&caller) || (applying && !PICKUP_WRITING.load(Ordering::Relaxed));
    let full = {
        let Ok(mut guard) = TEMP.lock() else {
            return;
        };
        let map = guard.get_or_insert_with(HashMap::new);
        let full = on && !map.contains_key(&id) && map.len() >= TEMP_MAX;
        if on && !full {
            let t = map.entry(id).or_insert(TempFlag { on_at: now, other_on_at: None, touched_at: None, touched_rva: 0 });
            t.on_at = now;
            if from_other {
                t.other_on_at = Some(now);
            }
        }
        // This module's own quiet clears and set-backs are `applying`: they never count as "touched".
        if !applying
            && let Some(t) = map.get_mut(&id)
        {
            t.touched_at = Some(now);
            t.touched_rva = caller;
        }
        full
    };
    if full && !TEMP_FULL_LOGGED.swap(true, Ordering::Relaxed) {
        log::info!("flag_sync: more than {TEMP_MAX} temp map flags seen — new ones are not followed at a world reset");
    }
}

/// A networked event-script set that changed nothing, in the 10 s after a load, a reset or a mode switch: the game
/// sends its flag packet all the same, so a stale flag on this game is sent to the other again. Log only; the event id
/// names the script (the tag of an event-script call holds the event instance at +8; its pointer is tested before it
/// is read, a fault inside the setter hook would not be a panic).
fn resend_line(r: &Registers, before: Option<(u32, Option<bool>)>, on: bool, caller: usize) {
    let Some((id, Some(old))) = before else {
        return;
    };
    if on != old
        || !RESEND_SITES_OK.load(Ordering::Relaxed)
        || !RET_EMEVD_NET.contains(&caller)
        || !in_session()
        || settled_in_world()
        || !capped(&RESEND_LOGS, 40)
    {
        return;
    }
    let tag = r.r9 as usize;
    let event = if peek::<u8>(tag) == 2 {
        let ev = peek::<usize>(tag + 8);
        if crate::door_watch::readable(ev, 0x38) { crate::door_watch::event_of(ev).map(|(event, _)| event) } else { None }
    } else {
        None
    };
    let event = event.map_or_else(|| "?".to_string(), |e| e.to_string());
    log::info!("flag: {id} {} again [networked, no change] event {event} — the game re-sends it", on_off(on));
}

// ---- pure rules (unit-tested in `drift_tests`) ----

/// What to do with a flag another game shared while this game changed it in the last [`LOCAL_HOLD`].
#[derive(Debug, PartialEq, Eq)]
enum Held {
    /// Both games read the same: nothing to write here; a guest's own world gets it.
    Agrees,
    /// This game's own scripts set it differently: never applied, now or later.
    LeftOwn,
    /// It differs only because of the game's own sync: ask the sender.
    Ask,
    Unread,
}

fn held_verdict(local: Option<bool>, incoming: bool, own_scripts_lately: bool) -> Held {
    match local {
        None => Held::Unread,
        Some(v) if v == incoming => Held::Agrees,
        Some(_) if own_scripts_lately => Held::LeftOwn,
        Some(_) => Held::Ask,
    }
}

/// What to do with the sender's answer about a held flag (`want` = the state it shared, `answer` = its state now).
#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Agree,
    LeftOwn,
    MovedOn,
    Apply,
    Unread,
}

fn ask_verdict(want: bool, answer: bool, local: Option<bool>, own_scripts_lately: bool) -> Answer {
    match local {
        None => Answer::Unread,
        Some(v) if v == want => Answer::Agree,
        Some(_) if own_scripts_lately => Answer::LeftOwn,
        Some(_) if answer != want => Answer::MovedOn,
        Some(_) => Answer::Apply,
    }
}

/// Both games asked each other about one flag: the host drops its own entry, so only the guest can apply and the host's
/// state stands. Returns whether this game drops its entry.
fn crossed_ask(this_is_host: bool, holds_same_id_from_asker: bool) -> bool {
    this_is_host && holds_same_id_from_asker
}

fn encode_is(on: bool, name: &str) -> String {
    format!("{}|{name}", u8::from(on))
}

fn decode_is(who: &str) -> Option<(bool, &str)> {
    let (state, name) = who.split_once('|')?;
    match state {
        "0" => Some((false, name)),
        "1" => Some((true, name)),
        _ => None,
    }
}

/// Whether a flag set is one the script means for every game at once and the game does not carry (pure): an event script's
/// networked set ([`RET_EMEVD_NET`]) of a map-block flag whose digit the game's own flag list leaves out ([`volatile_synced`]).
fn networked_uncarried(id: u32, class: Class, ret: usize) -> bool {
    class == Class::Emevd && RET_EMEVD_NET.contains(&ret) && id >= 10_000_000 && !volatile_synced(id)
}

/// Whether such a set goes out at the change here. Not while the scripts' start-up burst settles after a load or a reset, and
/// not for a group of flags of which one is on at a time: those go as one step (npc_steps).
fn networked_now(id: u32, class: Class, ret: usize, settled: bool) -> bool {
    networked_uncarried(id, class, ret)
        && settled
        && crate::solo_rules::live_networked_flags_now()
        && crate::solo_rules::live_world_flags()
        && !npc_steps::grouped(id)
}

static NETWORKED_LINES: AtomicU32 = AtomicU32::new(0);

/// Send a networked map flag as it is now (and keep a guest's own change to the host's world in its own world too).
fn send_networked(id: u32, on: bool) {
    let _ = with_learned(|l| l.settling.remove(&id));
    if crate::door_watch::take_line(&NETWORKED_LINES, 400, "flag_sync: networked flags sent at once") {
        log::info!("flag_sync: networked flag {id} {} sent at once", on_off(on));
    }
    crate::progress::report(if on { KIND_WORLD } else { KIND_STORY_OFF }, id, own_name());
    if keep_for_own_world(id) {
        home_write(id, on);
    }
}

/// A settled map flag: `(send it, write it into a guest's own world)`. Whether the game's own sync ever carried the id
/// is not an input.
fn settled_actions(still_on: bool, in_session: bool, guest_world: bool) -> (bool, bool) {
    (still_on && in_session, still_on && guest_world)
}

/// How an event script's "on" is shared.
#[derive(Debug, PartialEq, Eq)]
enum Share {
    Story,
    World,
    No,
}

fn emevd_share(id: u32, story_ok: bool, transient: bool, settled: bool, world_on: bool, map_only: bool) -> Share {
    if !transient && story_ok {
        Share::Story
    } else if !transient && settled && world_on && (id >= 10_000_000 || !map_only) {
        Share::World
    } else {
        Share::No
    }
}

/// Why a flag another game sent as a story or map flag is refused (each player's own, or not a map flag at all).
fn refuses_misfiled(kind: u8, id: u32, personal: bool, thing: Option<&'static str>, whose: Option<Whose>) -> Option<&'static str> {
    if kind == KIND_WORLD && id < 10_000_000 {
        return Some("not a map flag");
    }
    if !matches!(kind, KIND_STORY | KIND_STORY_OFF | KIND_WORLD) {
        return None;
    }
    if personal {
        return Some("an item flag group that is each player's own");
    }
    if thing.is_some() {
        return Some("a gesture, a tutorial or a time of day each player has for itself");
    }
    match whose {
        Some(Whose::HandIn) => Some("an item each player hands in for itself"),
        Some(Whose::Own) => Some("a per-player shop flag"),
        _ => None,
    }
}

/// A map flag this young may still be momentary (live: non-seed flags went off 6-19 s after turning on): not carried.
fn still_settling(age: std::time::Duration) -> bool {
    age < WORLD_SETTLE
}

/// A temp map flag the world's owner loses at a world reset (thousands digit 2 or 5 of a map id; four such flags proved
/// live, digit 3 not seen cleared and left alone).
fn reset_cleared(id: u32) -> bool {
    id >= 10_000_000 && matches!((id / 1000) % 10, 2 | 5)
}

/// The filter of the game's own list of flag changes to send (`0x1405CC240`, static): thousands digit 2, 3 or 5, and
/// the id 10,000-59,999 or at least 100,000. A write with the setter's 5th argument set (the home setter always) puts
/// such an id on that list.
pub(crate) fn volatile_synced(id: u32) -> bool {
    ((10_000..60_000).contains(&id) || id >= 100_000) && matches!((id / 1000) % 10, 2 | 3 | 5)
}

/// Whether a temp flag stays on at a followed reset: the other game set it on within [`RESET_LAG`].
fn reset_keeps(since_other_on: Option<std::time::Duration>) -> bool {
    matches!(since_other_on, Some(d) if d < RESET_LAG)
}

#[derive(Debug, PartialEq, Eq)]
enum Fix {
    Nothing,
    On,
    Off,
}

/// The host's answer about a temp flag after a followed reset: the guest takes the host's value both ways, unless this
/// game's own code touched the flag since the reset.
fn after_answer(host_on: bool, here: Option<bool>, touched_since_reset: bool) -> Fix {
    match here {
        _ if touched_since_reset => Fix::Nothing,
        Some(false) if host_on => Fix::On,
        Some(true) if !host_on => Fix::Off,
        _ => Fix::Nothing,
    }
}

fn encode_ids(name: &str, ids: &[u32]) -> String {
    let ids: Vec<String> = ids.iter().map(u32::to_string).collect();
    format!("{name}|{}", ids.join(","))
}

/// "name|id,id" (the name may hold a `|`); at most [`TEMP_CHUNK`] ids; an empty list is valid.
fn decode_ids(who: &str) -> Option<(&str, Vec<u32>)> {
    let (name, list) = who.rsplit_once('|')?;
    let ids = if list.is_empty() { Vec::new() } else { list.split(',').map(|v| v.parse().ok()).collect::<Option<Vec<u32>>>()? };
    (ids.len() <= TEMP_CHUNK).then_some((name, ids))
}

fn encode_states(name: &str, states: &[(u32, bool)]) -> String {
    let states: Vec<String> = states.iter().map(|(id, on)| format!("{id}{}", if *on { '+' } else { '-' })).collect();
    format!("{name}|{}", states.join(","))
}

fn decode_states(who: &str) -> Option<(&str, Vec<(u32, bool)>)> {
    let (name, list) = who.rsplit_once('|')?;
    let one = |v: &str| {
        let on = match v.chars().last()? {
            '+' => true,
            '-' => false,
            _ => return None,
        };
        Some((v[..v.len() - 1].parse::<u32>().ok()?, on))
    };
    let states = if list.is_empty() { Vec::new() } else { list.split(',').map(one).collect::<Option<Vec<(u32, bool)>>>()? };
    (states.len() <= TEMP_CHUNK).then_some((name, states))
}

/// Where a guest's pickup flag is written.
#[derive(Debug, PartialEq, Eq)]
enum Pickup {
    Nothing,
    /// The group is this character's own save in another's world: the quiet setter call is the whole write.
    Own,
    /// A per-world buffer (or an unreadable node): marked in this world's copy, and written home.
    WorldAndHome,
}

/// `node_kind`: the type of the flag group's node in the flag manager's tree (1 = a block of the save's own array, 2 =
/// a per-world buffer); `overlaid`: grace_map mirrors the group's writes into the own save block.
fn pickup_plan(world_type: u8, id: u32, node_kind: Option<u32>, overlaid: bool) -> Pickup {
    if world_type == 0 || id == 0 {
        Pickup::Nothing
    } else if node_kind == Some(1) || overlaid {
        Pickup::Own
    } else {
        Pickup::WorldAndHome
    }
}

/// Whether a pickup's flag stayed in this world's copy only because the game's own flag list carries its id
/// (`carried`). Not when the own save reads on all the same: an item copy's award sets the flag from the game's own
/// award site and the setter hook writes that one home, so the "not written home" line would be wrong for it.
fn kept_from_home(carried: bool, own: Option<bool>) -> bool {
    carried && own != Some(true)
}

/// Two samples of the same ids in the same order: how many read on before the reset call, and which of those read off
/// right after it.
fn reset_call_cleared(before: &[(u32, Option<bool>)], after: &[(u32, Option<bool>)]) -> (usize, Vec<u32>) {
    let was_on = before.iter().filter(|(_, v)| *v == Some(true)).count();
    let cleared =
        before.iter().zip(after).filter(|((_, b), (_, a))| *b == Some(true) && *a == Some(false)).map(|((id, _), _)| *id).collect();
    (was_on, cleared)
}

// ---- held flags ----

fn held_count(which: usize) {
    HELD_COUNTS[which].fetch_add(1, Ordering::Relaxed);
}

/// The own-world step of every "agrees" outcome, by the normal apply arm's rule ([`keep_for_own_world`]: NPC quest
/// blocks and ending requests are never written home here either). Empty on a host.
fn held_home(id: u32, want: bool) -> &'static str {
    if world_type() == 0 {
        ""
    } else if !keep_for_own_world(id) {
        "not kept"
    } else if home_value(id) == Some(want) {
        "unchanged"
    } else if home_write(id, want) {
        "written"
    } else {
        "NOT taken"
    }
}

fn own_world_note(home: &str) -> String {
    if home.is_empty() { String::new() } else { format!(" — own world {home}") }
}

/// A shared flag that arrived while this game changed it in the last 90 s (live switch `held_flags`).
fn held_arrival(e: &crate::progress::ProgressEvent) {
    let want = e.kind != KIND_STORY_OFF;
    let here = flag_value(e.id);
    let own = own_scripts_lately(e.id);
    let kind = kind_name(e.kind);
    match held_verdict(here, want, own.is_some()) {
        Held::Agrees => {
            let home = held_home(e.id, want);
            held_count(0);
            if capped(&HELD_AGREE_LOGS, 200) {
                log::info!("flag_sync: {kind} flag {} from {} already {} here{}", e.id, e.who, on_off(want), own_world_note(home));
            }
        }
        Held::LeftOwn => {
            held_count(1);
            if capped(&HELD_OWN_LOGS, 100) {
                log::info!(
                    "flag_sync: {kind} flag {} from {} left {} here — this game's own scripts set it {} s ago",
                    e.id,
                    e.who,
                    on_off_or(here),
                    own.map_or(0, |d| d.as_secs())
                );
            }
        }
        Held::Ask => {
            let entry = HeldFlag {
                id: e.id,
                want,
                from: e.from,
                who: e.who.clone(),
                due: std::time::Instant::now() + HELD_ASK_AFTER,
                tries: 0,
            };
            let Ok(mut held) = HELD.lock() else {
                return;
            };
            match held.iter_mut().find(|f| f.id == e.id) {
                // The entry is taken over: still one ask, counted once.
                Some(f) => *f = entry,
                None => {
                    if held.len() >= HELD_MAX {
                        held.remove(0);
                        held_count(7);
                    }
                    held.push(entry);
                    held_count(2);
                }
            }
            drop(held);
            if capped(&HELD_ASK_LOGS, 200) {
                log::info!(
                    "flag_sync: held {kind} flag {} from {} (here {}, last changed by the game's own sync) — asking {} in {} s",
                    e.id,
                    e.who,
                    on_off_or(here),
                    e.who,
                    HELD_ASK_AFTER.as_secs()
                );
            }
        }
        Held::Unread => {
            if capped(&HELD_UNREAD_LOGS, 20) {
                log::info!("flag_sync: {kind} flag {} from {} not readable here — nothing done", e.id, e.who);
            }
        }
    }
}

fn held_outcome(count: usize, line: impl FnOnce() -> String) {
    held_count(count);
    if capped(&HELD_OUTCOME_LOGS, 1000) {
        log::info!("flag_sync: held flag {}", line());
    }
}

fn held_agrees_now(id: u32, want: bool) {
    let home = held_home(id, want);
    held_outcome(6, || format!("{id}: already {} here now{}", on_off(want), own_world_note(home)));
}

fn held_left_own(id: u32, here: Option<bool>) {
    held_outcome(6, || format!("{id}: this game's own scripts set it since — left {}", on_off_or(here)));
}

/// Per frame in a session: the held flags that are due are settled, or their sender is asked (3 s after the message,
/// then every 5 s; three asks, so an unanswered entry lives 18 s).
fn held_tick(lobby: Option<LobbyState>) {
    if !matches!(lobby, Some(LobbyState::Host | LobbyState::Client)) {
        return;
    }
    let now = std::time::Instant::now();
    let due: Vec<HeldFlag> = {
        let Ok(mut held) = HELD.lock() else {
            return;
        };
        if held.iter().all(|f| f.due > now) {
            return;
        }
        let (due, keep): (Vec<HeldFlag>, Vec<HeldFlag>) = std::mem::take(&mut *held).into_iter().partition(|f| f.due <= now);
        *held = keep;
        due
    };
    for mut f in due {
        let here = flag_value(f.id);
        if here == Some(f.want) {
            held_agrees_now(f.id, f.want);
        } else if own_scripts_lately(f.id).is_some() {
            held_left_own(f.id, here);
        } else if f.tries >= HELD_TRIES {
            held_outcome(5, || format!("{}: no answer from {} after {HELD_TRIES} asks — left {} here", f.id, f.who, on_off_or(here)));
        } else {
            crate::progress::report(KIND_FLAG_ASK, f.id, own_name());
            f.tries += 1;
            f.due = now + HELD_ANSWER_WAIT;
            // Back into the list, unless a newer arrival for the id took its place meanwhile.
            match HELD.lock() {
                Ok(mut held) if !held.iter().any(|x| x.id == f.id) => held.push(f),
                _ => held_count(7),
            }
        }
    }
}

/// Another game asks for this game's state of a flag. Reads only; the answer goes to every game, the asker keeps the
/// one of the game it asked.
fn held_asked(e: &crate::progress::ProgressEvent, lobby: Option<LobbyState>) {
    let dropped = HELD.lock().ok().is_some_and(|mut held| {
        let holds = held.iter().any(|f| f.id == e.id && f.from == e.from);
        let drop = crossed_ask(lobby == Some(LobbyState::Host), holds);
        if drop {
            held.retain(|f| !(f.id == e.id && f.from == e.from));
        }
        drop
    });
    if dropped {
        held_outcome(6, || format!("{}: both games asked — the host's state stands", e.id));
    }
    if let Some(v) = flag_value(e.id) {
        crate::progress::report(KIND_FLAG_IS, e.id, encode_is(v, &own_name()));
    }
}

/// The answer to this game's ask: applied only when the sender still has the state it shared and this game's own
/// scripts are still quiet about the flag.
fn held_answered(e: &crate::progress::ProgressEvent) {
    let entry = HELD.lock().ok().and_then(|mut held| {
        let at = held.iter().position(|f| f.id == e.id && f.from == e.from && f.tries > 0)?;
        Some(held.remove(at))
    });
    let Some(f) = entry else {
        // An answer from a game that was not asked, or a late one.
        return;
    };
    let Some((answer, _)) = decode_is(&e.who) else {
        if let Ok(mut held) = HELD.lock() {
            held.push(f);
        }
        return;
    };
    let here = flag_value(f.id);
    match ask_verdict(f.want, answer, here, own_scripts_lately(f.id).is_some()) {
        Answer::Apply if f.want && crate::temp_life::refuse(f.id) => {
            held_outcome(6, || format!("{}: its map is not loaded here any more - nothing done", f.id));
        }
        Answer::Apply => {
            set_flag_to(f.id, f.want);
            if let Ok(mut m) = LAST_APPLIED.lock() {
                m.get_or_insert_with(HashMap::new).insert(f.from, std::time::Instant::now());
            }
            if keep_for_own_world(f.id) {
                home_write(f.id, f.want);
            }
            held_outcome(3, || format!("{}: {} still has it {} — applied now", f.id, f.who, on_off(f.want)));
        }
        Answer::MovedOn => {
            held_outcome(4, || format!("{}: {} no longer has it {} — nothing to do", f.id, f.who, on_off(f.want)));
        }
        Answer::Agree => held_agrees_now(f.id, f.want),
        Answer::LeftOwn => held_left_own(f.id, here),
        Answer::Unread => held_outcome(6, || format!("{}: not readable here — nothing done", f.id)),
    }
}

// ---- the session's end ----

/// The session edge: two frames out of a session end it (one unreadable frame does not).
fn session_edge(lobby: Option<LobbyState>) {
    if matches!(lobby, Some(LobbyState::Host | LobbyState::Client)) {
        // A session that begins in this character's own world: the last one's temp flags written home are not waited
        // for any longer (one log line).
        if !WAS_IN_SESSION.swap(true, Ordering::Relaxed) && world_type() == 0 {
            home_temp_read(HomeRead::NewSession);
        }
        OUT_TICKS.store(0, Ordering::Relaxed);
    } else if WAS_IN_SESSION.load(Ordering::Relaxed) && OUT_TICKS.fetch_add(1, Ordering::Relaxed) + 1 >= 2 {
        WAS_IN_SESSION.store(false, Ordering::Relaxed);
        OUT_TICKS.store(0, Ordering::Relaxed);
        session_over();
    }
}

/// A session is over. Nothing is sent or written: a map flag younger than the settle time may be momentary (and an off
/// of a map flag is never shared, so one written at the end could never be turned off again); the flags concerned are
/// named. The held flags' counts are logged and the session's records dropped.
fn session_over() {
    let mut young: HashMap<u32, std::time::Duration> =
        with_learned(|l| std::mem::take(&mut l.settling).into_iter().map(|(id, t)| (id, t.elapsed())).collect()).unwrap_or_default();
    for (id, age) in npc_steps::drop_settling() {
        let known = young.entry(id).or_insert(age);
        *known = (*known).max(age);
    }
    if !young.is_empty() {
        let mut ids: Vec<(u32, std::time::Duration)> = young.into_iter().collect();
        ids.sort_unstable_by_key(|(id, _)| *id);
        let named: Vec<String> =
            ids.iter().take(32).map(|(id, age)| format!("{id} ({:.1} s, {} now)", age.as_secs_f32(), on_off_or(flag_value(*id)))).collect();
        log::info!("flag_sync: session over — {} map flag(s) still settling are not carried: [{}]", ids.len(), named.join(", "));
    }
    let dropped = HELD.lock().map(|mut held| std::mem::take(&mut *held).len()).unwrap_or(0);
    HELD_COUNTS[7].fetch_add(dropped as u32, Ordering::Relaxed);
    let c: Vec<u32> = HELD_COUNTS.iter().map(|c| c.swap(0, Ordering::Relaxed)).collect();
    log::info!(
        "flag_sync: session over — held flags: {} agreed, {} left to this game's scripts, {} asked ({} applied, {} moved on, {} no answer, {} settled without an answer, {} dropped at the end)",
        c[0],
        c[1],
        c[2],
        c[3],
        c[4],
        c[5],
        c[6],
        c[7]
    );
    if let Ok(mut ask) = RESET_ASK.lock() {
        *ask = None;
    }
    if let Ok(mut before) = RESET_BEFORE.lock() {
        *before = None;
    }
    if let Ok(mut temp) = TEMP.lock() {
        *temp = None;
    }
    TEMP_FULL_LOGGED.store(false, Ordering::Relaxed);
    LEFT_OVER_LINES.store(0, Ordering::Relaxed);
    // A running reset watch is left to finish (it only logs). `HOME_TEMP` is kept too: it is read back at home.
}

// ---- world resets ----

/// The seen temp ids, newest "on" first (then by id), each with its last "on" from the other game.
fn seen_temp() -> Vec<(u32, Option<std::time::Instant>)> {
    let mut seen: Vec<(u32, std::time::Instant, Option<std::time::Instant>)> = TEMP
        .lock()
        .ok()
        .and_then(|t| t.as_ref().map(|m| m.iter().map(|(id, f)| (*id, f.on_at, f.other_on_at)).collect()))
        .unwrap_or_default();
    seen.sort_unstable_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    seen.into_iter().map(|(id, _, other)| (id, other)).collect()
}

/// When this game's own code last called the setter for a seen temp flag, and from where.
fn temp_touched(id: u32) -> Option<(std::time::Instant, usize)> {
    TEMP.lock().ok().and_then(|t| t.as_ref().and_then(|m| m.get(&id).and_then(|f| f.touched_at.map(|at| (at, f.touched_rva)))))
}

/// Just before the game's world reset (game thread, the same call): what the seen temp map flags read.
pub(crate) fn before_world_reset() {
    if !ARMED.load(Ordering::Relaxed) {
        return;
    }
    let ids: Vec<u32> = seen_temp().into_iter().take(RESET_WATCH_IDS).map(|(id, _)| id).collect();
    let sample: FlagSample = ids.into_iter().map(|id| (id, flag_value(id))).collect();
    if let Ok(mut before) = RESET_BEFORE.lock() {
        *before = Some(sample);
    }
}

/// Right after the game's world reset (game thread, the same call, before the game restarts any script). On every game:
/// whether the call itself cleared the seen temp map flags (log), and a 60-frame watch of them. On a guest that follows
/// its host's reset (live switch `reset_temp_flags`): the owner's reset clears its temp map flags, a guest's followed
/// reset left its copy on and its restarted scripts sent the stale ones back (2026-12-04: 10012805), so the stale
/// copies are turned off without sending anything, and the host is asked for its values of every one that was on.
pub(crate) fn after_world_reset(followed: bool) {
    // The world's scripts restart after the reset: draw_watch logs their instructions anew.
    crate::draw_watch::new_generation(if followed { "the host's world reset, followed" } else { "this world's reset" });
    // Event 950's verdict lines start a new restart generation (live switch `melina_watch`).
    crate::solo_rules::story_rest_world_reset();
    if !ARMED.load(Ordering::Relaxed) {
        return;
    }
    // Out of a session in its own world, this call is the reset of a return in place (instant_leave; a rest's reset
    // runs this only in a session): the temp map flags the session wrote home are read once (log only).
    if !followed && world_type() == 0 && lobby() == Some(LobbyState::None) {
        home_temp_read(HomeRead::InPlace);
    }
    let before = RESET_BEFORE
        .lock()
        .ok()
        .and_then(|mut b| b.take())
        .unwrap_or_else(|| seen_temp().into_iter().take(RESET_WATCH_IDS).map(|(id, _)| (id, None)).collect());
    let mut after: FlagSample = before.iter().map(|(id, _)| (*id, flag_value(*id))).collect();
    let (was_on, cleared) = reset_call_cleared(&before, &after);
    if was_on > 0 {
        log::info!(
            "flag_sync: world reset — {} of {was_on} seen temp map flags that read on before it read off right after it {:?}",
            cleared.len(),
            &cleared[..cleared.len().min(16)]
        );
    }
    if followed && lobby() == Some(LobbyState::Client) && world_type() != 0 && switch_on(Live::ResetTempFlags) {
        follow_reset();
        // The watch's baseline is taken after the clears, so they are not logged as changes "without the setter".
        for (id, v) in after.iter_mut() {
            *v = flag_value(*id);
        }
    }
    if after.is_empty() {
        return;
    }
    let now = std::time::Instant::now();
    if let Ok(mut watch) = RESET_WATCH.lock() {
        *watch = Some(ResetWatch { at: now, frames: RESET_WATCH_FRAMES, lines: 0, changes: 0, last: after, sampled: now });
    }
}

/// The guest's half of a followed reset: every seen temp flag that is on is read first; the newest [`TEMP_ASK_MAX`] are
/// cleared quietly unless the other game set them on within [`RESET_LAG`] (the host's own scripts set theirs again
/// before the guest follows), and the host is asked about all of them, cleared or kept. The rest are left as they are.
/// docs/plans/2026-12-07c/05 (decision 4, `wipe_reset_first`): every on flag of the fight's blocks
/// (`boss_rules::reset_fight_blocks`: only a wipe owed and confirmed by the host's notice, never an old fight's) is taken
/// too, past the newest 56 (the same keep rule); the 56 stays the ask limit.
fn follow_reset() {
    let on_now: Vec<(u32, Option<std::time::Duration>)> = seen_temp()
        .into_iter()
        .filter(|(id, _)| flag_value(*id) == Some(true))
        .map(|(id, other)| (id, other.map(|t| t.elapsed())))
        .collect();
    let blocks = if crate::solo_rules::live_wipe_reset_first() { crate::boss_rules::reset_fight_blocks() } else { Vec::new() };
    let plan = follow_plan(&on_now, &blocks);
    let more = plan.left.len();
    if more > 0 {
        // Spec 2026-12-05b/06 item 5 (log only): the first resets of a session name the ids left as they are.
        if LEFT_OVER_LINES.fetch_add(1, Ordering::Relaxed) < LEFT_OVER_LINES_MAX {
            log::info!("{}", left_over_text(&plan.left));
        } else {
            log::info!(
                "flag_sync: following a world reset — {more} more temp map flag(s) are on here and left as they are (over the limit of {TEMP_ASK_MAX})"
            );
        }
    }
    let FollowPlan { cleared, kept, asked, fight_extra, .. } = plan;
    for id in &cleared {
        set_flag_quiet(*id, false);
    }
    let fight = if blocks.is_empty() {
        String::new()
    } else {
        format!("; {fight_extra} of the remaining in the fight's block [{}]", wipe_blocks_text(&blocks))
    };
    log::info!(
        "flag_sync: following a world reset — cleared {cleared:?}, kept (set again by the host in the last {} s) {kept:?}; asking the host about {}{fight}",
        RESET_LAG.as_secs(),
        asked.len()
    );
    if asked.is_empty() {
        return;
    }
    send_temp_ask(&asked);
    let now = std::time::Instant::now();
    if let Ok(mut ask) = RESET_ASK.lock() {
        *ask = Some(ResetAsk { at: now, asked_at: now, tries: 1, pending: asked });
    }
}

/// Followed resets of a session whose left-over temp flags are named (spec 2026-12-05b/06 item 5), and the ids a line.
const LEFT_OVER_LINES_MAX: u32 = 5;
const LEFT_OVER_IDS_MAX: usize = 150;
static LEFT_OVER_LINES: AtomicU32 = AtomicU32::new(0);

/// The line naming the temp map flags a followed reset leaves as they are (pure): at most [`LEFT_OVER_IDS_MAX`] ids.
fn left_over_text(left: &[u32]) -> String {
    let shown: Vec<String> = left.iter().take(LEFT_OVER_IDS_MAX).map(u32::to_string).collect();
    let rest = left.len().saturating_sub(LEFT_OVER_IDS_MAX);
    format!(
        "flag_sync: following a world reset — {} more temp map flag(s) are on here and left as they are (over the limit of {TEMP_ASK_MAX}): [{}]{}",
        left.len(),
        shown.join(", "),
        if rest > 0 { format!(" and {rest} more") } else { String::new() }
    )
}

/// A followed reset's plan (pure, decision 4 of docs/plans/2026-12-07c/05): `on_now` (id, since the other game last set
/// it on), newest first; `blocks` the fight's (empty: build 23's newest-56 rule alone). Cleared or kept by
/// [`reset_keeps`]; asked about at most [`TEMP_ASK_MAX`]; the rest left.
#[derive(Debug, Default, PartialEq, Eq)]
struct FollowPlan {
    cleared: Vec<u32>,
    kept: Vec<u32>,
    asked: Vec<u32>,
    left: Vec<u32>,
    fight_extra: usize,
}

fn follow_plan(on_now: &[(u32, Option<std::time::Duration>)], blocks: &[u32]) -> FollowPlan {
    let ids: Vec<u32> = on_now.iter().map(|(id, _)| *id).collect();
    let plan = unseamless_core::wipe::reset_plan(&ids, blocks, TEMP_ASK_MAX);
    let since = |id: u32| on_now.iter().find(|(i, _)| *i == id).and_then(|(_, d)| *d);
    let (kept, cleared): (Vec<u32>, Vec<u32>) = plan.taken.iter().copied().partition(|id| reset_keeps(since(*id)));
    FollowPlan { cleared, kept, asked: plan.asked, left: plan.left, fight_extra: plan.fight_extra }
}

/// `0xa000000, 0x3c2a2400` (the wipe lines).
fn wipe_blocks_text(blocks: &[u32]) -> String {
    blocks.iter().map(|b| format!("{b:#x}")).collect::<Vec<_>>().join(", ")
}

/// The ids a wipe's reset clears (pure): every seen temp id that reads on and belongs to one of `blocks`, no cap.
fn wipe_reset_ids(on_now: &[u32], blocks: &[u32]) -> Vec<u32> {
    unseamless_core::wipe::ids_in_blocks(on_now, blocks)
}

/// The ids cleared by the last [`wipe_reset`] and when, for its load-end check.
static WIPE_CLEARED: Mutex<Option<(Vec<u32>, std::time::Instant)>> = Mutex::new(None);
/// A reset before the reload belongs to a wipe set at most this long after it (the reset follows the wipe by seconds).
const WIPE_CLEARED_FOR: std::time::Duration = std::time::Duration::from_secs(120);
static WIPE_RESET_LINES: AtomicU32 = AtomicU32::new(0);
const WIPE_RESET_LINES_MAX: u32 = 40;

/// Review of spec 05 (finding 7): the wipe reset's line count is per session (boss_rules starts it again at a
/// session's start).
pub(crate) fn wipe_lines_new_session() {
    WIPE_RESET_LINES.store(0, Ordering::Relaxed);
}

/// docs/plans/2026-12-07c/05 (decision 2, `wipe_reset_first`): a guest that owes a wipe clears, before its reload call,
/// every temp map flag of `blocks` in the seen-temp set that reads on (quietly, no cap, no ask: the host's own reset
/// clears them; its scripts' later sets reach this game as usual). Returns the count.
pub(crate) fn wipe_reset(blocks: &[u32]) -> usize {
    let on_now: Vec<u32> = seen_temp().into_iter().map(|(id, _)| id).filter(|id| flag_value(*id) == Some(true)).collect();
    let ids = wipe_reset_ids(&on_now, blocks);
    for id in &ids {
        temp_write(*id, false);
    }
    if let Ok(mut c) = WIPE_CLEARED.lock() {
        *c = Some((ids.clone(), std::time::Instant::now()));
    }
    if crate::door_watch::take_line(&WIPE_RESET_LINES, WIPE_RESET_LINES_MAX, "flag_sync: wipe reset lines") {
        log::info!(
            "flag_sync: wipe reset before the reload - {} flags of blocks [{}] cleared (no cap){}",
            ids.len(),
            wipe_blocks_text(blocks),
            if ids.is_empty() { String::new() } else { format!(": {:?}", &ids[..ids.len().min(16)]) }
        );
    }
    ids.len()
}

/// Same spec, the load-end check (research 1's fallback; boss_rules at the first load end after the wipe): the ids the
/// reset cleared that read on again (and that the other game did not set since) are cleared again with a "not stuck"
/// line; when no reset ran before the reload (the notice came during the load), `blocks` are reset here, keeping what
/// the other game set since the wipe (`owed_at`).
pub(crate) fn wipe_load_end(blocks: &[u32], owed_at: std::time::Instant) {
    let set_by_other_since = |id: u32, t: std::time::Instant| {
        TEMP.lock().ok().is_some_and(|m| m.as_ref().is_some_and(|m| m.get(&id).is_some_and(|f| f.other_on_at.is_some_and(|o| o > t))))
    };
    // A reset of an earlier wipe (no load end followed it, say the session ended) is not this one's.
    let before = WIPE_CLEARED.lock().ok().and_then(|mut c| c.take()).filter(|(_, at)| *at + WIPE_CLEARED_FOR >= owed_at);
    let line = |text: String| {
        if crate::door_watch::take_line(&WIPE_RESET_LINES, WIPE_RESET_LINES_MAX, "flag_sync: wipe reset lines") {
            log::info!("{text}");
        }
    };
    match before {
        Some((ids, at)) => {
            let again: Vec<u32> =
                ids.iter().copied().filter(|id| flag_value(*id) == Some(true) && !set_by_other_since(*id, at)).collect();
            if again.is_empty() {
                line(format!(
                    "flag_sync: wipe reset before the reload - held through the load ({} cleared, none read on again at the load end)",
                    ids.len()
                ));
                return;
            }
            for id in &again {
                temp_write(*id, false);
            }
            line(format!(
                "flag_sync: wipe reset before the reload - not stuck ({} of {} read on again at the load end: {:?}; cleared again)",
                again.len(),
                ids.len(),
                &again[..again.len().min(8)]
            ));
        }
        None => {
            let on_now: Vec<u32> = seen_temp().into_iter().map(|(id, _)| id).filter(|id| flag_value(*id) == Some(true)).collect();
            let ids: Vec<u32> =
                wipe_reset_ids(&on_now, blocks).into_iter().filter(|id| !set_by_other_since(*id, owed_at)).collect();
            for id in &ids {
                temp_write(*id, false);
            }
            line(format!(
                "flag_sync: wipe reset at the load end - {} flags of blocks [{}] cleared (no cap; no reset ran before the reload)",
                ids.len(),
                wipe_blocks_text(blocks)
            ));
        }
    }
}

fn send_temp_ask(ids: &[u32]) {
    let name = own_name();
    for chunk in ids.chunks(TEMP_CHUNK) {
        crate::progress::report(KIND_TEMP_ASK, chunk.len() as u32, encode_ids(&name, chunk));
    }
}

/// A quiet write of a temp flag that the reset watch must not log as a change "without the setter".
fn temp_write(id: u32, on: bool) {
    TEMP_WRITING.store(true, Ordering::Relaxed);
    set_flag_quiet(id, on);
    TEMP_WRITING.store(false, Ordering::Relaxed);
    if let Ok(mut watch) = RESET_WATCH.lock()
        && let Some(w) = watch.as_mut()
        && let Some(entry) = w.last.iter_mut().find(|(i, _)| *i == id)
    {
        entry.1 = Some(on);
    }
}

/// A guest that followed this host's reset asks what the host reads now (its own scripts ran 0.2-0.7 s after its reset,
/// the ask arrives 1.3-2.2 s after it). Reads only.
fn temp_asked(e: &crate::progress::ProgressEvent, lobby: Option<LobbyState>) {
    if lobby != Some(LobbyState::Host) {
        return;
    }
    let Some((who, ids)) = decode_ids(&e.who) else {
        return;
    };
    let states: Vec<(u32, bool)> =
        ids.into_iter().filter(|id| reset_cleared(*id)).map(|id| (id, flag_value(id) == Some(true))).collect();
    crate::progress::report(KIND_TEMP_IS, states.len() as u32, encode_states(&own_name(), &states));
    let on = states.iter().filter(|(_, on)| *on).count();
    log::info!("flag_sync: {who} asked about {} temp map flag(s) after a world reset — {on} on here", states.len());
}

/// The host's answer: the guest takes the host's value both ways (set back, or cleared late), unless this game's own
/// code touched the flag since the reset. Only a host answers, so with two guests each takes the host's answer to
/// either ask, which is the host's state all the same.
fn temp_answered(e: &crate::progress::ProgressEvent, lobby: Option<LobbyState>) {
    if lobby != Some(LobbyState::Client) {
        return;
    }
    let Some((who, states)) = decode_states(&e.who) else {
        return;
    };
    let (at, mine): (std::time::Instant, Vec<(u32, bool)>) = {
        let Ok(mut guard) = RESET_ASK.lock() else {
            return;
        };
        let Some(ask) = guard.as_mut() else {
            return;
        };
        let mine: Vec<(u32, bool)> = states.iter().copied().filter(|(id, _)| ask.pending.contains(id)).collect();
        ask.pending.retain(|id| !mine.iter().any(|(m, _)| m == id));
        let at = ask.at;
        if ask.pending.is_empty() {
            *guard = None;
        }
        (at, mine)
    };
    if mine.is_empty() {
        return;
    }
    let (mut on, mut set, mut cl, mut left) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (id, host_on) in mine {
        if host_on {
            on.push(id);
        }
        // A flag about this guest alone (its presence in a map, temp_life.rs; its place in a boss fight, fight_mark.rs) is not
        // the host's to change, and a flag of a map left since is not turned on again.
        let touched = temp_touched(id).is_some_and(|(t, _)| t > at) || crate::temp_life::present(id) || crate::fight_mark::own_flag(id);
        if host_on && crate::temp_life::refuse(id) {
            continue;
        }
        let here = flag_value(id);
        match after_answer(host_on, here, touched) {
            Fix::On => {
                temp_write(id, true);
                set.push(id);
            }
            Fix::Off => {
                temp_write(id, false);
                cl.push(id);
            }
            Fix::Nothing if touched && here.is_some_and(|v| v != host_on) => left.push(id),
            Fix::Nothing => {}
        }
    }
    if set.is_empty() && cl.is_empty() && left.is_empty() {
        log::info!("flag_sync: after the world reset {who} has {on:?} on — nothing to change");
    } else {
        log::info!(
            "flag_sync: after the world reset {who} has {on:?} on — set back {set:?}, cleared {cl:?}, left as this game set them since {left:?}"
        );
    }
}

/// docs/plans/2026-12-08/14-smaller-logs-and-missing-probes.md decision 1 (`log_budgets`): one flag's `flag:` lines and one
/// temp flag's reset-watch lines, each at most 2 a load (build 24: 359 KB of `flag:` lines on the host; one guest temp
/// flag, 18002023, alone wrote 666 reset-watch lines). A flag's first lines of a load are always written. Review: "a
/// load" is [`crate::world_load::log_scope`], which also starts over when a session member joins or leaves.
static FLAG_LINE_CAPS: std::sync::Mutex<Option<unseamless_core::log_budget::PerKey<u32>>> = std::sync::Mutex::new(None);
static TEMP_LINE_CAPS: std::sync::Mutex<Option<unseamless_core::log_budget::PerKey<u32>>> = std::sync::Mutex::new(None);

/// Whether flag `id`'s line is written under `caps` (one cap line a load; a busy lock writes the line, as build 24 did).
fn flag_line_open(caps: &std::sync::Mutex<Option<unseamless_core::log_budget::PerKey<u32>>>, id: u32, what: &str, max: u32) -> bool {
    use unseamless_core::log_budget::{Admit, Per, cap_line};
    if !crate::solo_rules::live_log_budgets() {
        return true;
    }
    // Review: the scope also moves when a member joins or leaves (a host stays in one load through a guest's rejoin).
    let scope = crate::world_load::log_scope();
    let step = match caps.try_lock() {
        Ok(mut g) => g.get_or_insert_with(Default::default).admit(scope, id, max),
        Err(_) => return true,
    };
    match step {
        Admit::Write => true,
        Admit::Cap => {
            log::info!("{} (first: flag {id})", cap_line(what, max, Per::Load));
            false
        }
        Admit::Skip => false,
    }
}

/// Per frame: the reset watch (in or out of a session), and the time-out of a followed reset's ask.
fn reset_tick(lobby: Option<LobbyState>) {
    if let Some(mut w) = RESET_WATCH.lock().ok().and_then(|mut w| w.take()) {
        let now = std::time::Instant::now();
        for entry in w.last.iter_mut() {
            let (id, last) = *entry;
            let v = flag_value(id);
            if v == last {
                continue;
            }
            entry.1 = v;
            w.changes += 1;
            if w.lines < RESET_WATCH_LINES
                && flag_line_open(&TEMP_LINE_CAPS, id, "reset-watch lines of one temp flag", unseamless_core::log_budget::TEMP_FLAG_LINES)
            {
                w.lines += 1;
                let ms = w.at.elapsed().as_millis();
                match temp_touched(id).filter(|(t, _)| *t > w.sampled) {
                    Some((_, rva)) => log::info!("flag_sync: temp flag {id} {} +{ms} ms after the reset by rva {rva:#x}", on_off_or(v)),
                    None => log::info!("flag_sync: temp flag {id} {} without the setter +{ms} ms after the reset", on_off_or(v)),
                }
            }
        }
        w.sampled = now;
        w.frames = w.frames.saturating_sub(1);
        if w.frames == 0 {
            log::info!("flag_sync: reset watch over — {} temp flag change(s) in {RESET_WATCH_FRAMES} frames", w.changes);
        } else if let Ok(mut slot) = RESET_WATCH.lock()
            && slot.is_none()
        {
            // Stored back, unless a newer reset started its own watch meanwhile.
            *slot = Some(w);
        }
    }
    let (pending, again) = {
        let Ok(mut guard) = RESET_ASK.lock() else {
            return;
        };
        if lobby != Some(LobbyState::Client) {
            *guard = None;
            return;
        }
        let Some(ask) = guard.as_mut() else {
            return;
        };
        if ask.pending.is_empty() {
            *guard = None;
            return;
        }
        if ask.asked_at.elapsed() < RESET_ANSWER_WAIT {
            return;
        }
        let pending = ask.pending.clone();
        let again = ask.tries < RESET_TRIES;
        if again {
            ask.tries += 1;
            ask.asked_at = std::time::Instant::now();
        } else {
            *guard = None;
        }
        (pending, again)
    };
    if again {
        send_temp_ask(&pending);
        log::info!("flag_sync: no answer about {pending:?} after a world reset — asked again");
    } else {
        // The flags stay at their provisional state: cleared, or kept.
        log::info!("flag_sync: no answer about {pending:?} after a world reset — left as they are");
    }
}

// ---- temp flags written home, read back at home (log only) ----

/// At most this many temp ids written home are kept for the read back.
const HOME_TEMP_MAX: usize = 64;

/// The temp map flags ([`reset_cleared`]) that [`home_write`] turned on in this character's own save. Kept past the
/// session's end (unlike `TEMP`) for one question: do they read off again once this game is back in its own world,
/// after a return in place and after a load? Log only: nothing here writes a flag, and the only game call is the flag
/// read the own world's checks use ([`home_value`]), on the game thread, in game.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct HomeTemp {
    /// In the order written, no id twice, at most [`HOME_TEMP_MAX`].
    ids: Vec<u32>,
    /// Writes of further ids while the list was full (an id over the limit that is written again counts again).
    more: u32,
    /// Read once after a return in place; the list then waits for the first load at home.
    read_in_place: bool,
}
static HOME_TEMP: Mutex<Option<HomeTemp>> = Mutex::new(None);
/// join_speed's count of loads started, on the last frame (or own-save write) in another's world.
static AWAY_LOADS: AtomicU32 = AtomicU32::new(0);

/// An occasion to read the temp flags written home, or to give them up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HomeRead {
    /// The world reset of a return in place has run, in this character's own world ([`after_world_reset`]).
    InPlace,
    /// The once-per-load first frame in game in its own world ([`own_world_tick`]). `loaded`: a load started since
    /// this game was last in another's world (false: the return in place's own "world change without a load").
    FirstFrame { loaded: bool },
    /// A session begins in this character's own world.
    NewSession,
}

/// One more temp id written home: kept unless it is known or the list is full (then counted).
fn home_temp_add(list: &mut HomeTemp, id: u32) {
    if list.ids.contains(&id) {
        return;
    }
    if list.ids.len() < HOME_TEMP_MAX {
        list.ids.push(id);
    } else {
        list.more = list.more.saturating_add(1);
    }
}

/// What an occasion does with the list: the line to log (if any) and the list that stays (`None`: dropped). `read`
/// gives the own world's value of an id; it is called only for a line that prints values. A return in place is read
/// once and the list kept; the first load at home is read and the list dropped (the last occasion there is: no rest at
/// home is seen by this module); a new session ends the wait with the ids.
fn home_temp_step(mut list: HomeTemp, occasion: HomeRead, read: impl Fn(u32) -> Option<bool>) -> (Option<String>, Option<HomeTemp>) {
    const HEAD: &str = "flag_sync: temp flags written home last session";
    if list.ids.is_empty() {
        return (None, None);
    }
    let more = if list.more > 0 { format!(" (+{} more not kept)", list.more) } else { String::new() };
    let after = match occasion {
        HomeRead::NewSession => {
            let what = if list.read_in_place { "not read at home after a load" } else { "never read at home" };
            return (Some(format!("{HEAD}, {what} (a new session began): {:?}{more}", list.ids)), None);
        }
        HomeRead::InPlace if list.read_in_place => return (None, Some(list)),
        HomeRead::InPlace => "an in-place return",
        HomeRead::FirstFrame { loaded: false } => return (None, Some(list)),
        HomeRead::FirstFrame { loaded: true } => "a load",
    };
    let (mut on, mut off, mut unread) = (Vec::new(), Vec::new(), Vec::new());
    for id in &list.ids {
        match read(*id) {
            Some(true) => on.push(*id),
            Some(false) => off.push(*id),
            None => unread.push(*id),
        }
    }
    let unread = if unread.is_empty() { String::new() } else { format!(" unread {unread:?}") };
    let line = format!("{HEAD}, read at home after {after}: on {on:?} off {off:?}{unread}{more}");
    if occasion == HomeRead::InPlace {
        list.read_in_place = true;
        (Some(line), Some(list))
    } else {
        (Some(line), None)
    }
}

/// [`home_write`] turned a temp map flag on in the own save (any thread; only the lock, nothing called while it is
/// held). A list that was read at home already is of an earlier stay whose next session's start was not seen from
/// home: it ends with its line and a new list starts.
fn home_temp_note(id: u32) {
    AWAY_LOADS.store(crate::join_speed::loads(), Ordering::Relaxed);
    let earlier = {
        let Ok(mut guard) = HOME_TEMP.lock() else {
            return;
        };
        let earlier = if guard.as_ref().is_some_and(|l| l.read_in_place) { guard.take() } else { None };
        home_temp_add(guard.get_or_insert_with(HomeTemp::default), id);
        earlier
    };
    if let Some(list) = earlier
        && let (Some(line), _) = home_temp_step(list, HomeRead::NewSession, |_| None)
    {
        log::info!("{line}");
    }
}

/// One occasion, on the game thread, in this character's own world (the callers see to both; the two that read flags
/// run in game, never in a load): the list is copied out, the flags are read with no lock held, the line is logged and
/// what stays is stored. Nothing is added meanwhile ([`home_write`] does nothing in the own world).
fn home_temp_read(occasion: HomeRead) {
    let Some(list) = HOME_TEMP.lock().ok().and_then(|g| g.clone()) else {
        return;
    };
    let (line, next) = home_temp_step(list, occasion, home_value);
    if let Some(line) = line {
        log::info!("{line}");
    }
    if let Ok(mut guard) = HOME_TEMP.lock() {
        *guard = next;
    }
}

// ---- pickups ----

/// A guest's map pickup or item copy sets its item flag at once (live switch `pickup_flags`; with it off, the old
/// [`keep_for_home`]). Static, 2.7.2.0: the game's pickup sets no flag for a guest in another's world (`0x140562080`
/// skips it), so the flag was never in the guest's own save and the name-keyed ledger alone remembered the pickup. The
/// write is the quiet setter call: where the flag's group is this character's own save in another's world (the grace
/// groups 60-89, groups 6-8, the personal groups; node type 1 or a grace_map overlay) that is the whole write; a group
/// in a per-world buffer is marked there and written home with the game's home setter — unless the id is one the game's
/// own flag list carries (the home setter always puts it on that list, which would mark the host's copy taken): then
/// this world's copy only. Returns whether the own save reads the flag on; if not, the caller refuses the item again
/// for this run only (memory, never written anywhere). Game thread only (the pickup hook after the original,
/// items_both's copy tick).
pub(crate) fn pickup_kept(id: u32) -> bool {
    if !switch_on(Live::PickupFlags) {
        keep_for_home(id);
        return true;
    }
    let world = world_type();
    if world == 0 || id == 0 {
        // The game set it itself.
        return true;
    }
    let fm = peek::<usize>(BASE.load(Ordering::Relaxed) + FLAG_MAN_OFFSET);
    let kind = if fm >= 0x10000 && peek::<u32>(fm + 0x1C) == 1000 {
        crate::quest_watch::node(fm, id / 1000).map(|n| peek::<u32>(n + 0x28))
    } else {
        None
    };
    let plan = pickup_plan(world, id, kind, crate::grace_map::is_overlaid(id / 1000));
    let wrote = flag_value(id) != Some(true);
    if wrote {
        PICKUP_WRITING.store(true, Ordering::Relaxed);
        set_flag_quiet(id, true);
        PICKUP_WRITING.store(false, Ordering::Relaxed);
    }
    let carried = volatile_synced(id);
    if plan == Pickup::WorldAndHome && !carried {
        home_write(id, true);
    }
    let own = home_value(id);
    // (home_write notes its own writes in the proof file.)
    if plan == Pickup::Own && wrote && own == Some(true) {
        proof_note(id, true);
    }
    if capped(&PICKUP_LOGS, 500) {
        let group = id / 1000;
        let k = kind.map_or_else(|| "?".to_string(), |k| k.to_string());
        // With own-world writes switched off (`world_changes`) items_both's ledger keeps refusing it, not this run alone.
        let again = if home_writes_off(id) {
            "refused again as a guest by this name's ledger (own-world writes are switched off)"
        } else {
            "refused again in this run only"
        };
        let unsure = if own == Some(true) { String::new() } else { format!(" — NOT confirmed; {again}") };
        match plan {
            Pickup::Own => log::info!(
                "flag_sync: pickup flag {id} set in this character's own save (group {group} kind {k}; own save reads {}){unsure}",
                on_off_or(own)
            ),
            _ if kept_from_home(carried, own) => log::info!(
                "flag_sync: pickup flag {id} set in this world's copy only — its id is one the game's own flag list carries to the other game, so it is not written home; {again}"
            ),
            _ => log::info!(
                "flag_sync: pickup flag {id} set in this world's copy and written home (group {group} kind {k}; own save reads {}){unsure}",
                on_off_or(own)
            ),
        }
    }
    own == Some(true)
}

// ---- the persistence proof ----

/// `home-written.txt` beside the logs: every own-save write made from co-op, `{run}|{id}|{0|1}|{name}`, and a marker
/// `{run}|0|h|{name}` when that character came home in the run. Flag ids and character names only; never read to write
/// a flag; not a log (not uploaded). The first own-world load of a later process compares it with the save: did a save
/// made in another's world keep those writes?
fn proof_file() -> Option<std::path::PathBuf> {
    Some(crate::logger::active_log_dir()?.parent()?.join("home-written.txt"))
}

fn proof_run() -> String {
    crate::logger::active_run_id().unwrap_or_else(|| "unknown-run".to_string()).replace('|', "_")
}

/// A character name as the proof file holds it (one line).
fn proof_name(name: &str) -> String {
    name.replace(['\r', '\n'], " ")
}

/// One line appended (create + append, errors ignored; the worst case of a race with the rewrite is one lost line).
fn proof_append(name: &str, id: u32, state: &str) {
    use std::io::Write;
    if let Some(path) = proof_file()
        && let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path)
    {
        let _ = writeln!(f, "{}|{id}|{state}|{}", proof_run(), proof_name(name));
    }
}

fn proof_note(id: u32, on: bool) {
    let name = own_name();
    if name == "Your partner" {
        return;
    }
    proof_append(&name, id, if on { "1" } else { "0" });
    if let Ok(mut dirty) = PROOF_DIRTY.lock() {
        dirty.get_or_insert_with(HashSet::new).insert(name);
    }
}

enum ProofLine {
    Flag(u32, bool),
    WentHome,
}

/// `run|id|state|name`: the name is the rest of the line and may hold a `|`; state `h` only with id 0.
fn proof_parse(line: &str) -> Option<(&str, ProofLine, &str)> {
    let mut parts = line.splitn(4, '|');
    let run = parts.next().filter(|r| !r.is_empty())?;
    let id: u32 = parts.next()?.parse().ok()?;
    let state = parts.next()?;
    let name = parts.next()?;
    let what = match (state, id) {
        ("h", 0) => ProofLine::WentHome,
        ("0", id) if id != 0 => ProofLine::Flag(id, false),
        ("1", id) if id != 0 => ProofLine::Flag(id, true),
        _ => return None,
    };
    Some((run, what, name))
}

#[derive(Debug, PartialEq, Eq)]
struct ProofRun {
    run: String,
    /// The run's last word was going home (its flags are empty then): it proves nothing about a save made in another's
    /// world.
    went_home: bool,
    flags: Vec<(u32, bool)>,
}

/// What earlier runs of `name` expect of its save, by run in file order: the last state per flag; a marker drops the
/// flags written before it.
fn proof_expect(text: &str, this_run: &str, name: &str) -> Vec<ProofRun> {
    let mut runs: Vec<ProofRun> = Vec::new();
    for line in text.lines() {
        let Some((run, what, who)) = proof_parse(line) else {
            continue;
        };
        if who != name || run == this_run {
            continue;
        }
        let at = runs.iter().position(|r| r.run == run).unwrap_or_else(|| {
            runs.push(ProofRun { run: run.to_string(), went_home: false, flags: Vec::new() });
            runs.len() - 1
        });
        let r = &mut runs[at];
        match what {
            ProofLine::WentHome => {
                r.flags.clear();
                r.went_home = true;
            }
            ProofLine::Flag(id, on) => {
                r.went_home = false;
                match r.flags.iter_mut().find(|(f, _)| *f == id) {
                    Some(f) => f.1 = on,
                    None => r.flags.push((id, on)),
                }
            }
        }
    }
    runs
}

/// The file once `name`'s earlier runs were checked: without their lines; this run's and other names' stay, in order;
/// lines that do not parse are dropped; at most the last [`PROOF_MAX_LINES`] lines.
fn proof_keep(text: &str, this_run: &str, name: &str) -> String {
    let kept: Vec<&str> =
        text.lines().filter(|line| proof_parse(line).is_some_and(|(run, _, who)| who != name || run == this_run)).collect();
    kept[kept.len().saturating_sub(PROOF_MAX_LINES)..].iter().map(|line| format!("{line}\n")).collect()
}

/// At the first own-world load of a process, per character: do the flags earlier runs wrote from co-op still read as
/// written? Log only; nothing is written into the save.
fn proof_check(when: &str) {
    let name = own_name();
    if name == "Your partner" {
        // Not readable yet: the first frame at home checks.
        return;
    }
    let name = proof_name(&name);
    let first = PROOF_CHECKED.lock().ok().is_some_and(|mut c| c.get_or_insert_with(HashSet::new).insert(name.clone()));
    if !first {
        return;
    }
    let Some(path) = proof_file() else {
        return;
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let this_run = proof_run();
    let runs = proof_expect(&text, &this_run, &name);
    if runs.is_empty() {
        return;
    }
    for run in &runs {
        if run.went_home {
            log::info!(
                "flag_sync: first load of a new run ({when}) — run {} went home before it ended; its co-op writes say nothing about a save made in another's world",
                run.run
            );
            continue;
        }
        let missing: Vec<u32> = run.flags.iter().filter(|(id, on)| flag_value(*id) != Some(*on)).map(|(id, _)| *id).collect();
        let (m, k) = (run.flags.len(), run.flags.len() - missing.len());
        let note = if missing.is_empty() { String::new() } else { format!(" (missing {:?})", &missing[..missing.len().min(32)]) };
        log::info!(
            "flag_sync: first load of a new run ({when}) — {k} of {m} flags written from co-op in run {} still read as written{note}",
            run.run
        );
    }
    let _ = std::fs::write(&path, proof_keep(&text, &this_run, &name));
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

#[cfg(test)]
mod objact_flag_tests {
    use super::*;
    use std::time::Duration;

    /// A peer's object flag is "alone" when this game set no `[Object]` flag of that id in the last 10 s.
    #[test]
    fn an_object_flag_with_no_door_use_here_is_noted() {
        assert!(object_use_missing(None));
        assert!(!object_use_missing(Some(Duration::from_secs(3))));
        assert!(!object_use_missing(Some(OBJECT_USE_WINDOW)));
        assert!(object_use_missing(Some(Duration::from_secs(11))));
    }
}

#[cfg(test)]
mod drift_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_held_flag_that_agrees_goes_home_and_only_a_sync_difference_is_asked() {
        assert_eq!(held_verdict(Some(true), true, false), Held::Agrees);
        assert_eq!(held_verdict(Some(true), true, true), Held::Agrees);
        assert_eq!(held_verdict(Some(false), false, true), Held::Agrees);
        assert_eq!(held_verdict(Some(false), true, false), Held::Ask);
        assert_eq!(held_verdict(Some(true), false, false), Held::Ask);
        assert_eq!(held_verdict(None, true, false), Held::Unread);
        assert_eq!(held_verdict(None, false, true), Held::Unread);
    }

    #[test]
    fn a_flag_this_games_scripts_set_differently_is_never_applied_late() {
        assert_eq!(held_verdict(Some(false), true, true), Held::LeftOwn);
        assert_eq!(held_verdict(Some(true), false, true), Held::LeftOwn);
        // The door case of PORT item 70: the sender still has it on, this game's door script moved on.
        assert_eq!(ask_verdict(true, true, Some(false), true), Answer::LeftOwn);
    }

    #[test]
    fn an_answer_is_applied_only_when_the_sender_still_has_it() {
        assert_eq!(ask_verdict(true, true, Some(false), false), Answer::Apply);
        assert_eq!(ask_verdict(false, false, Some(true), false), Answer::Apply);
        assert_eq!(ask_verdict(true, false, Some(false), false), Answer::MovedOn);
        assert_eq!(ask_verdict(true, true, Some(true), false), Answer::Agree);
        assert_eq!(ask_verdict(true, false, Some(true), true), Answer::Agree);
        assert_eq!(ask_verdict(true, true, None, false), Answer::Unread);
    }

    #[test]
    fn crossed_asks_end_with_the_hosts_state() {
        assert!(crossed_ask(true, true));
        assert!(!crossed_ask(true, false));
        assert!(!crossed_ask(false, true));
        assert!(!crossed_ask(false, false));
    }

    #[test]
    fn the_flag_answer_reads_back() {
        assert_eq!(decode_is(&encode_is(true, "Tarnished")), Some((true, "Tarnished")));
        assert_eq!(decode_is(&encode_is(false, "Tarnished")), Some((false, "Tarnished")));
        // A name may hold the separator.
        assert_eq!(decode_is(&encode_is(true, "a|b")), Some((true, "a|b")));
        assert_eq!(decode_is("2|Tarnished"), None);
        assert_eq!(decode_is("Tarnished"), None);
        assert_eq!(decode_is(""), None);
    }

    #[test]
    fn a_settled_map_flag_is_sent_and_kept_whatever_the_games_sync_did() {
        assert_eq!(settled_actions(true, true, true), (true, true));
        assert_eq!(settled_actions(true, true, false), (true, false));
        assert_eq!(settled_actions(false, true, true), (false, false));
        assert_eq!(settled_actions(false, true, false), (false, false));
    }

    /// Spec 2026-12-28/04 decision 6: Gostoc's 10009500 (2003[69], digit 9) and a lift's 10000510 go at the change; the
    /// digits the game's own sync carries, plain sets, talk and global flags do not.
    #[test]
    fn a_networked_digit_9_flag_goes_at_once() {
        let [single, batch] = RET_EMEVD_NET;
        assert!(networked_uncarried(10_009_500, Class::Emevd, single));
        assert!(networked_uncarried(10_000_510, Class::Emevd, batch));
        for carried in [10_002_731, 10_003_734, 10_005_250, 1_042_365_210] {
            assert!(!networked_uncarried(carried, Class::Emevd, single), "{carried}: the game's own sync sends it");
        }
        assert!(!networked_uncarried(10_009_500, Class::Emevd, 0x56_D19A), "2003[66] keeps the 20 s path");
        assert!(!networked_uncarried(10_009_355, Class::Talk, single));
        assert!(!networked_uncarried(9_020, Class::Emevd, single), "not a map flag");
        // An NPC's group stays one step.
        assert!(npc_steps::grouped(10_009_514) && !npc_steps::grouped(10_009_500));
        // Not in the settle window.
        assert!(networked_now(10_009_500, Class::Emevd, single, true));
        assert!(!networked_now(10_009_500, Class::Emevd, single, false));
    }

    #[test]
    fn an_event_flag_under_eight_digits_is_never_a_map_flag() {
        // The host's key-item flag and a quest flag the story rule refused: no map flag with the switch, one without.
        for id in [710_000, 1_706] {
            assert_eq!(emevd_share(id, false, false, true, true, true), Share::No, "{id}");
            assert_eq!(emevd_share(id, false, false, true, true, false), Share::World, "{id}");
        }
        assert_eq!(emevd_share(10_012_805, false, false, true, true, true), Share::World);
        assert_eq!(emevd_share(1_706, true, false, true, true, true), Share::Story);
        // Temporary state, the load window and the world_flags switch still hold everything back.
        assert_eq!(emevd_share(10_012_805, false, true, true, true, true), Share::No);
        assert_eq!(emevd_share(10_012_805, false, false, false, true, true), Share::No);
        assert_eq!(emevd_share(10_012_805, false, false, true, false, true), Share::No);

        let no = Some(Whose::NoShopFlag);
        assert_eq!(refuses_misfiled(KIND_WORLD, 710_000, false, None, no), Some("not a map flag"));
        assert!(refuses_misfiled(KIND_STORY, 710_000, true, None, no).is_some());
        assert!(refuses_misfiled(KIND_STORY_OFF, 100_050, false, None, Some(Whose::Own)).is_some());
        assert_eq!(refuses_misfiled(KIND_WORLD, 1_042_362_217, false, None, no), None);
        assert_eq!(refuses_misfiled(KIND_BOSS, 710_000, true, None, Some(Whose::Own)), None);
        // Spec 2026-12-28/13: a boss's story flag is taken, a hand-in, a gesture and a tutorial never.
        assert_eq!(refuses_misfiled(KIND_STORY, 9_101, false, None, Some(Whose::Story)), None);
        assert_eq!(refuses_misfiled(KIND_WORLD, 1_038_419_270, false, None, Some(Whose::Story)), None);
        assert!(refuses_misfiled(KIND_STORY, 11_109_712, false, None, Some(Whose::HandIn)).is_some_and(|why| why.contains("hands in")));
        assert!(refuses_misfiled(KIND_STORY, 60_835, false, Some("gesture"), no).is_some_and(|why| why.contains("gesture")));
        // Tables not built yet: taken, as before.
        assert_eq!(refuses_misfiled(KIND_STORY, 9_101, false, None, None), None);
    }

    /// Spec 2026-12-28/13 decisions 1 and 2, with the live tables' shape: the switch off is builds 23-28.
    #[test]
    fn a_boss_story_flag_is_the_storys_and_a_stock_flag_the_players() {
        let t = Tables {
            per_player: [9_101, 67_000, 100_150, 11_109_745, 1_037_469_300].into(),
            shop_stock: [67_000, 100_150].into(),
            ..Tables::default()
        };
        for (id, on, off) in [
            (9_101, Whose::Story, Whose::Own),
            (67_000, Whose::Own, Whose::Own),
            (100_150, Whose::Own, Whose::Own),
            (11_109_745, Whose::HandIn, Whose::Own),
            (1_037_469_300, Whose::HandIn, Whose::Own),
            // In no shop row.
            (11_109_882, Whose::HandIn, Whose::NoShopFlag),
            (9_100, Whose::NoShopFlag, Whose::NoShopFlag),
        ] {
            assert_eq!((whose_in(&t, id, true), whose_in(&t, id, false)), (on, off), "{id}");
        }
    }

    #[test]
    fn a_flag_younger_than_the_settle_time_is_not_carried() {
        assert!(still_settling(Duration::from_secs(3)));
        assert!(still_settling(Duration::from_millis(19_900)));
        assert!(!still_settling(Duration::from_secs(20)));
    }

    /// Spec 2026-12-28/03: only the flag packets' sets may be refused; the answer about a claimed block never.
    #[test]
    fn only_a_flag_packet_can_be_refused() {
        assert!(from_flag_packet(0x5D_3876) && from_flag_packet(0x5C_EBEF));
        assert!(!RET_BLOCK_ANSWER.iter().any(|r| from_flag_packet(*r)));
        assert!(RET_BLOCK_ANSWER.iter().all(|r| RET_NET_RECEIVED.contains(r)));
        assert!(!from_flag_packet(RET_EMEVD_NET[0]) && !from_flag_packet(0), "this game's own scripts");
    }

    #[test]
    fn only_temp_map_flags_follow_a_reset() {
        for id in [10_012_805, 18_005_012, 1_042_362_217, 1_042_375_005] {
            assert!(reset_cleared(id), "{id}");
        }
        for id in [10_010_801, 1_042_373_700, 1_042_367_060, 60_220, 2_500] {
            assert!(!reset_cleared(id), "{id}");
        }
    }

    #[test]
    fn the_games_list_filter_reads_as_the_games() {
        for id in [10_012_805, 1_042_362_217, 1_042_373_700, 12_000, 402_000] {
            assert!(volatile_synced(id), "{id}");
        }
        for id in [1_042_367_060, 10_007_452, 60_220, 99_000, 520_040, 9_000] {
            assert!(!volatile_synced(id), "{id}");
        }
    }

    #[test]
    fn a_temp_flag_the_host_set_again_is_kept_and_every_one_takes_the_hosts_answer() {
        assert!(reset_keeps(Some(Duration::from_secs(1))));
        assert!(!reset_keeps(Some(Duration::from_secs(4))));
        assert!(!reset_keeps(None));

        assert_eq!(after_answer(true, Some(false), false), Fix::On);
        assert_eq!(after_answer(false, Some(true), false), Fix::Off);
        assert_eq!(after_answer(true, Some(true), false), Fix::Nothing);
        assert_eq!(after_answer(false, Some(false), false), Fix::Nothing);
        // This game's own code touched it since the reset: left alone, both ways.
        assert_eq!(after_answer(true, Some(false), true), Fix::Nothing);
        assert_eq!(after_answer(false, Some(true), true), Fix::Nothing);
        assert_eq!(after_answer(true, None, false), Fix::Nothing);
        assert_eq!(after_answer(false, None, false), Fix::Nothing);
    }

    #[test]
    fn the_temp_flag_lists_read_back_and_fit_one_message() {
        let name = "N".repeat(48);
        let ids: Vec<u32> = (0..TEMP_CHUNK as u32).map(|i| 1_042_362_200 + i).collect();
        let states: Vec<(u32, bool)> = ids.iter().map(|id| (*id, id % 2 == 0)).collect();
        let (asked, answered) = (encode_ids(&name, &ids), encode_states(&name, &states));
        assert!(asked.len() <= unseamless_core::protocol::MAX_PROGRESS_NAME, "{}", asked.len());
        assert!(answered.len() <= unseamless_core::protocol::MAX_PROGRESS_NAME, "{}", answered.len());
        assert_eq!(decode_ids(&asked), Some((name.as_str(), ids.clone())));
        assert_eq!(decode_states(&answered), Some((name.as_str(), states.clone())));
        // An empty list is a valid message; a name may hold the separator.
        assert_eq!(decode_ids(&encode_ids("a|b", &[])), Some(("a|b", Vec::new())));
        assert_eq!(decode_states(&encode_states("a|b", &[])), Some(("a|b", Vec::new())));
        // A 15th id is refused, and so is anything that is not a list.
        let mut long = ids.clone();
        long.push(1_042_362_299);
        assert_eq!(decode_ids(&encode_ids(&name, &long)), None);
        let long: Vec<(u32, bool)> = long.iter().map(|id| (*id, true)).collect();
        assert_eq!(decode_states(&encode_states(&name, &long)), None);
        assert_eq!(decode_ids("name|12,x"), None);
        assert_eq!(decode_states("name|12"), None);
        assert_eq!(decode_states("name|+"), None);
        assert_eq!(decode_ids("no separator"), None);
    }

    #[test]
    fn a_guests_pickup_flag_goes_to_its_own_save() {
        // A grace group is the guest's own save in another's world; an overlaid one is mirrored there.
        assert_eq!(pickup_plan(1, 60_220, Some(1), false), Pickup::Own);
        assert_eq!(pickup_plan(1, 71_100, Some(2), true), Pickup::Own);
        // A map block's flag lives in the other world's buffer; an unreadable node takes the same path.
        assert_eq!(pickup_plan(1, 1_042_367_060, Some(2), false), Pickup::WorldAndHome);
        assert_eq!(pickup_plan(1, 1_042_367_060, None, false), Pickup::WorldAndHome);
        // In its own world the game set the flag itself.
        assert_eq!(pickup_plan(0, 60_220, Some(1), false), Pickup::Nothing);
        assert_eq!(pickup_plan(1, 0, Some(1), false), Pickup::Nothing);
    }

    #[test]
    fn a_carried_pickup_flag_is_called_copy_only_just_when_the_own_save_does_not_have_it() {
        // A map pickup of an id the game's flag list carries: this world's copy only, the own save reads off.
        assert!(kept_from_home(true, Some(false)));
        assert!(kept_from_home(true, None));
        // An item copy's award of such an id: the setter hook wrote it home, the line must not say it was not.
        assert!(!kept_from_home(true, Some(true)));
        // An id the list does not carry never gets the "copy only" line.
        assert!(!kept_from_home(false, Some(false)));
        assert!(!kept_from_home(false, Some(true)));
    }

    #[test]
    fn a_reset_sample_counts_only_flags_that_were_on_before() {
        let before = [(1, Some(true)), (2, Some(false)), (3, Some(true)), (4, None), (5, Some(true)), (6, Some(true))];
        let after = [(1, Some(false)), (2, Some(false)), (3, Some(true)), (4, Some(false)), (5, None), (6, Some(false))];
        assert_eq!(reset_call_cleared(&before, &after), (4, vec![1, 6]));
        assert_eq!(reset_call_cleared(&[], &[]), (0, Vec::new()));
    }

    #[test]
    fn temp_flags_written_home_are_kept_once_each_up_to_the_limit() {
        let mut list = HomeTemp::default();
        for id in [10_012_502, 10_012_805, 10_012_502] {
            home_temp_add(&mut list, id);
        }
        assert_eq!(list, HomeTemp { ids: vec![10_012_502, 10_012_805], more: 0, read_in_place: false });
        for i in 0..70 {
            home_temp_add(&mut list, 20_002_000 + i);
        }
        assert_eq!(list.ids.len(), HOME_TEMP_MAX);
        assert_eq!(list.ids[..3], [10_012_502, 10_012_805, 20_002_000]);
        assert_eq!(list.more, 8);
        // A kept id written again is not counted as one more.
        home_temp_add(&mut list, 10_012_805);
        assert_eq!((list.ids.len(), list.more), (HOME_TEMP_MAX, 8));
    }

    #[test]
    fn temp_flags_written_home_are_read_after_each_kind_of_return_and_dropped_after_the_load() {
        let fresh = || HomeTemp { ids: vec![10_012_502, 10_012_805, 10_015_000], more: 0, read_in_place: false };
        let read = |id: u32| match id {
            10_012_502 => Some(true),
            10_015_000 => None,
            _ => Some(false),
        };
        let no_read = |_: u32| -> Option<bool> { panic!("no flag is read for this") };
        // A return in place: read once, kept for the first load.
        let (line, kept) = home_temp_step(fresh(), HomeRead::InPlace, read);
        assert_eq!(
            line.as_deref(),
            Some(
                "flag_sync: temp flags written home last session, read at home after an in-place return: on [10012502] off [10012805] unread [10015000]"
            )
        );
        let kept = kept.expect("kept for the first load at home");
        assert!(kept.read_in_place);
        assert_eq!(kept.ids, fresh().ids);
        // The first frame at home that follows without a load, and a later reset at home: no line, nothing read, kept.
        assert_eq!(home_temp_step(kept.clone(), HomeRead::FirstFrame { loaded: false }, no_read), (None, Some(kept.clone())));
        assert_eq!(home_temp_step(kept.clone(), HomeRead::InPlace, no_read), (None, Some(kept.clone())));
        // Then the first load at home: read again, dropped.
        let all_off = |_: u32| Some(false);
        assert_eq!(
            home_temp_step(kept.clone(), HomeRead::FirstFrame { loaded: true }, all_off),
            (
                Some(
                    "flag_sync: temp flags written home last session, read at home after a load: on [] off [10012502, 10012805, 10015000]"
                        .to_string()
                ),
                None
            )
        );
        // A return through a load: the one read, dropped. The first frame at home before any load keeps the list unread.
        assert_eq!(home_temp_step(fresh(), HomeRead::FirstFrame { loaded: false }, no_read), (None, Some(fresh())));
        let (line, kept_after_load) = home_temp_step(fresh(), HomeRead::FirstFrame { loaded: true }, read);
        assert_eq!(
            line.as_deref(),
            Some("flag_sync: temp flags written home last session, read at home after a load: on [10012502] off [10012805] unread [10015000]")
        );
        assert_eq!(kept_after_load, None);
        // A new session before any read, and before the load's read: the ids, no flag read, dropped.
        assert_eq!(
            home_temp_step(fresh(), HomeRead::NewSession, no_read),
            (
                Some(
                    "flag_sync: temp flags written home last session, never read at home (a new session began): [10012502, 10012805, 10015000]"
                        .to_string()
                ),
                None
            )
        );
        assert_eq!(
            home_temp_step(kept, HomeRead::NewSession, no_read),
            (
                Some(
                    "flag_sync: temp flags written home last session, not read at home after a load (a new session began): [10012502, 10012805, 10015000]"
                        .to_string()
                ),
                None
            )
        );
        // The overflow is named at the end of every line; an empty list logs nothing and goes.
        let full = HomeTemp { ids: vec![10_012_502], more: 3, read_in_place: false };
        assert_eq!(
            home_temp_step(full.clone(), HomeRead::FirstFrame { loaded: true }, read).0.as_deref(),
            Some("flag_sync: temp flags written home last session, read at home after a load: on [10012502] off [] (+3 more not kept)")
        );
        assert_eq!(
            home_temp_step(full, HomeRead::NewSession, no_read).0.as_deref(),
            Some("flag_sync: temp flags written home last session, never read at home (a new session began): [10012502] (+3 more not kept)")
        );
        assert_eq!(home_temp_step(HomeTemp::default(), HomeRead::InPlace, no_read), (None, None));
    }

    #[test]
    fn the_proof_keeps_the_last_state_per_flag_and_marks_a_run_that_went_home() {
        let text = "\
run-a|110|1|Tarnished
run-a|9116|1|Tarnished
run-a|110|0|Tarnished
run-a|300|1|Other
not a proof line
run-a|x|1|Tarnished
run-a|5|h|Tarnished
run-b|4698|1|Tarnished
run-b|0|h|Tarnished
run-c|9000|1|Tarnished
run-c|0|h|Tarnished
run-c|9020|1|Tarnished
run-now|3626|1|Tarnished
run-a|77|1|a|b
";
        let runs = proof_expect(text, "run-now", "Tarnished");
        assert_eq!(
            runs,
            vec![
                // On then off of one id gives off.
                ProofRun { run: "run-a".to_string(), went_home: false, flags: vec![(110, false), (9116, true)] },
                // The run's last word was going home: it proves nothing, and has no flags.
                ProofRun { run: "run-b".to_string(), went_home: true, flags: Vec::new() },
                // Flags written after a marker are checked alone.
                ProofRun { run: "run-c".to_string(), went_home: false, flags: vec![(9020, true)] },
            ]
        );
        // A name may hold the separator.
        assert_eq!(
            proof_expect(text, "run-now", "a|b"),
            vec![ProofRun { run: "run-a".to_string(), went_home: false, flags: vec![(77, true)] }]
        );
        // The rewrite: this character's earlier runs go; another character's and this run's lines stay, in order;
        // lines that do not parse are dropped.
        assert_eq!(proof_keep(text, "run-now", "Tarnished"), "run-a|300|1|Other\nrun-now|3626|1|Tarnished\nrun-a|77|1|a|b\n");
        // At most the newest PROOF_MAX_LINES lines.
        let long: String = (0..PROOF_MAX_LINES + 10).map(|i| format!("run-now|{}|1|Tarnished\n", i + 1)).collect();
        let kept = proof_keep(&long, "run-now", "Tarnished");
        assert_eq!(kept.lines().count(), PROOF_MAX_LINES);
        assert_eq!(kept.lines().next(), Some("run-now|11|1|Tarnished"));
        assert_eq!(kept.lines().last(), Some(format!("run-now|{}|1|Tarnished", PROOF_MAX_LINES + 10).as_str()));
    }
}

#[cfg(test)]
mod left_over_tests {
    use super::*;

    #[test]
    fn a_followed_reset_names_the_temp_flags_it_leaves() {
        assert_eq!(
            left_over_text(&[10352650, 10352651]),
            "flag_sync: following a world reset — 2 more temp map flag(s) are on here and left as they are (over the limit of 56): [10352650, 10352651]"
        );
        let many: Vec<u32> = (1..=160).collect();
        let line = left_over_text(&many);
        assert!(line.contains("— 160 more temp map flag(s)"));
        assert!(line.contains(", 150]"), "{line}");
        assert!(!line.contains("151"), "at most 150 ids");
        assert!(line.ends_with(" and 10 more"));
    }
}

#[cfg(test)]
mod melina_watch_tests {
    use super::*;

    /// The give probe's line (docs/plans/2026-12-05b/05-melina-torrent-probes.md): category, id, quantity, caller and
    /// lobby; this mod's own copies are marked.
    #[test]
    fn the_give_probe_line_reads_as_specified() {
        assert_eq!(
            give_probe_text(4, 130, 1, RET_TALK_GIVE_DIRECT, Some(LobbyState::Host), false),
            "flag_sync: item give: category 4 id 130 x1 (caller rva 0xea9cf5, lobby Some(Host))"
        );
        assert!(give_probe_text(4, 130, 1, 0, None, true).ends_with("(caller rva 0x0, lobby None; this mod's own copy)"));
    }

    /// The Melina flag line names each flag with 1, 0 or ? (unreadable).
    #[test]
    fn the_melina_flag_line_reads_as_specified() {
        let line = melina_flags_text("the host's 0x68 send", &[Some(true), Some(true), Some(true), Some(true), None]);
        assert_eq!(line, "flag_sync: cutscene message for event 950 — here 9000 1 9001 1 9021 1 951 1 953 ? (the host's 0x68 send)");
        assert!(MELINA_TALK_FLAGS.contains(&4681));
    }

    /// One message seen by several hooks writes one line (review of spec 05: the host's instruction, play and send in
    /// one call); a changed value, or the same values a second later, is a new line.
    #[test]
    fn one_message_writes_one_flag_line() {
        let t = std::time::Instant::now();
        let v = [Some(true), Some(true), Some(true), Some(true), Some(true)];
        assert!(melina_line_due(None, &v, t), "the first line");
        let last = (v, t);
        assert!(!melina_line_due(Some(&last), &v, t), "the same call's other hooks");
        assert!(!melina_line_due(Some(&last), &v, t + std::time::Duration::from_millis(40)), "the guest's play a frame later");
        let mut changed = v;
        changed[2] = Some(false);
        assert!(melina_line_due(Some(&last), &changed, t + std::time::Duration::from_millis(40)), "9021 changed in between");
        assert!(melina_line_due(Some(&last), &v, t + MELINA_SAME_MESSAGE), "a later message");
    }
}

#[cfg(test)]
mod sign_flag_tests {
    use super::*;

    /// docs/plans/2026-12-06/09-summon-signs-probe.md: the watched set takes real ids once each, up to its size.
    #[test]
    fn a_sign_flag_joins_once_and_only_while_there_is_room() {
        assert!(sign_flag_joins(&[], 10008600));
        assert!(!sign_flag_joins(&[10008600], 10008600));
        assert!(sign_flag_joins(&[10008600], 10008601));
        assert!(!sign_flag_joins(&[], 0));
        assert!(!sign_flag_joins(&[], u32::MAX));
        let full: Vec<u32> = (1..=SIGN_FLAGS_MAX as u32).collect();
        assert!(!sign_flag_joins(&full, 999));
        assert!(sign_flag_joins(&full[..SIGN_FLAGS_MAX - 1], 999));
    }

    /// An edge is a value that changed; an unread value falls back to the set's own value.
    #[test]
    fn only_a_changed_sign_flag_is_an_edge() {
        assert_eq!(sign_flag_moved(Some(false), Some(true), true), Some(true));
        assert_eq!(sign_flag_moved(Some(true), Some(false), false), Some(false));
        assert_eq!(sign_flag_moved(Some(true), Some(true), true), None);
        assert_eq!(sign_flag_moved(Some(false), None, false), None);
        assert_eq!(sign_flag_moved(Some(false), None, true), Some(true));
        assert_eq!(sign_flag_moved(None, Some(true), true), Some(true));
    }

    #[test]
    fn the_sign_flag_line_names_the_game_that_set_it() {
        assert_eq!(sign_flag_line(10008600, true, false, true), "flag_sync: sign flag 10008600 on (this game)");
        assert_eq!(sign_flag_line(10008601, false, true, true), "flag_sync: sign flag 10008601 off (from the other game)");
        assert_eq!(
            sign_flag_line(5, true, true, false),
            "flag_sync: sign flag 5 on (from the other game; its value before could not be read)"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// docs/plans/2026-12-08/06-spirit-ashes-in-co-op.md decision 6: a Talk flag set while a rebirth monument's command
    /// runs stays local; any other talk's flag, a flag of another class, or the switch off (build 24) is shared as before.
    #[test]
    fn stone_flags_stay_local() {
        let stone = |e: u32| unseamless_core::spirits::is_stone_esd(e, &[]);
        assert!(stone_flag_stays_local(true, Some(2000), stone, true));
        assert!(!stone_flag_stays_local(true, Some(2000), stone, false), "switch off: build 24");
        assert!(!stone_flag_stays_local(false, Some(2000), stone, true), "not a Talk flag");
        assert!(!stone_flag_stays_local(true, Some(1000), stone, true), "another talk");
        assert!(!stone_flag_stays_local(true, None, stone, true), "the running talk is not known");
        assert!(!stone_flag_stays_local(true, Some(-1), stone, true));
    }

    /// docs/plans/2026-12-08/09-the-games-own-banners.md decision 4: the setter's grace arm asks game_banner::grace_lit,
    /// which reports a light only when the partner's own touch did not cause it (the core rule flag_sync follows).
    #[test]
    fn a_light_by_the_partners_touch_is_not_reported() {
        use unseamless_core::banners::{LightSource, light_source, reported};
        let ms = Duration::from_millis;
        // The guest's game lit the host's discovery 16 ms after the host's 4079 arrived: not this player's discovery.
        let source = light_source(None, Some(ms(16)));
        assert_eq!(source, LightSource::PartnerTouch);
        assert!(!reported(source, true));
        // Its own touch, or a script, is still reported; with the switch off, build 24 reported every light.
        assert!(reported(light_source(Some(ms(50)), Some(ms(16))), true));
        assert!(reported(light_source(None, None), true));
        assert!(reported(source, false));
        // The arm is in the setter, before the report.
        let text = include_str!("flag_sync.rs");
        let arm = text.find("if class == Class::Grace && !crate::game_banner::grace_lit(id)").expect("the grace arm");
        let report = text.find("crate::progress::report(sync_kind, id, own_name());").expect("the report");
        assert!(arm < report);
    }

    /// Owner ruling R3: our boss text is gone on every path (no switch): no source file of the crate holds it, and the
    /// boss arm and game_banner never call coop_messages for a boss.
    #[test]
    fn no_boss_text_on_any_path() {
        let old = ["defeated a ", "great enemy"].concat();
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).expect("src folder").flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    out.push(path);
                }
            }
        }
        let mut files = Vec::new();
        walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
        for path in files {
            let text = std::fs::read_to_string(&path).expect("source file");
            assert!(!text.contains(&old), "{} still holds the old boss text", path.display());
        }
        let banner = include_str!("game_banner.rs");
        let boss = &banner[banner.find("// ---- boss kills").expect("boss part")..banner.find("// ---- the frame tick").expect("tick part")];
        assert!(!boss.contains("show_notice") && !boss.contains("coop_messages"), "a boss path shows a text");
        let text = include_str!("flag_sync.rs");
        let arm = &text[text.find("if e.kind == KIND_BOSS {").expect("boss arm")..];
        let arm = &arm[..arm.find("log::info!(\"flag_sync: applied").expect("arm end")];
        assert!(!arm.contains("notice("), "the boss arm shows a text");
    }

    /// docs/plans/2026-12-07c/05 (decision 2): the wipe's reset clears every on flag of the fight's blocks (G 02:00:58:
    /// the 56 cap left 118 others on), and nothing of another block.
    #[test]
    fn wipe_reset_has_no_cap() {
        let mut on: Vec<u32> = (0..174).map(|i| 10_002_000 + i * 3).collect();
        on.extend([11_052_800, 1_042_362_800, 71_800]);
        let ids = wipe_reset_ids(&on, &[0x0A00_0000]);
        assert_eq!(ids.len(), 174);
        assert!(ids.len() > TEMP_ASK_MAX);
        assert!(!ids.contains(&11_052_800) && !ids.contains(&1_042_362_800) && !ids.contains(&71_800));
        assert_eq!(wipe_reset_ids(&on, &[]), Vec::<u32>::new());
    }

    /// Same spec (decision 4): a followed reset clears every on flag of the fight's block, past the newest 56; the
    /// other blocks keep the newest-56 rule and the asks stay at 56; a flag the host set again within 3 s is kept.
    #[test]
    fn follow_reset_clears_the_whole_fight_block() {
        // Newest first: 70 flags of another block, then 120 of the fight's (Margit, m10_00).
        let mut on: Vec<(u32, Option<Duration>)> = (0..70).map(|i| (11_052_000 + i, None)).collect();
        on.extend((0..120).map(|i| (10_002_000 + i, None)));
        on.push((10_002_860, Some(Duration::from_millis(800))));
        let plan = follow_plan(&on, &[0x0A00_0000]);
        assert_eq!(plan.cleared.len(), 56 + 120);
        assert_eq!(plan.kept, vec![10_002_860], "set again by the host within the lag");
        assert_eq!(plan.left.len(), 70 - 56);
        assert_eq!(plan.asked.len(), TEMP_ASK_MAX);
        assert_eq!(plan.fight_extra, 121);
        assert!((0..120).all(|i| plan.cleared.contains(&(10_002_000 + i))));
        // The switch off (no blocks): build 23's newest-56 rule exactly.
        let old = follow_plan(&on, &[]);
        assert_eq!(old.cleared.len() + old.kept.len(), TEMP_ASK_MAX);
        assert_eq!(old.left.len(), on.len() - TEMP_ASK_MAX);
        assert_eq!(old.fight_extra, 0);
    }

    /// docs/plans/2026-12-07c/08-world-mirror-npcs.md decision 5 (review fix): build 23's learned list is carried into
    /// the new file once, without the NPC quest blocks and spot groups (10009514, 3269 and their families); the old file
    /// stays for a rollback; nothing happens again once the new file exists, or without an old one.
    #[test]
    fn the_old_transient_file_is_carried_without_the_npc_groups() {
        assert!(!carried(10_009_514) && !carried(3269) && !carried(10_009_614) && !carried(4160) && !carried(1_042_369_100));
        assert!(carried(553) && carried(9801) && carried(4318 + 1000) && carried(1_042_363_740) && carried(18_002_100));
        assert!(carried(2999) && !carried(3000) && !carried(4999) && carried(5000) && carried(9_514));
        let dir = std::env::temp_dir().join(format!("unseamless-carry-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        assert_eq!(carry_old(&dir), None);
        let old = "10009514\n3269\n\n553\n1042363740\n10009614\n9801\n";
        std::fs::write(dir.join(OLD_TRANSIENT_FILE), old).expect("old file");
        assert_eq!(carry_old(&dir), Some((3, 3)));
        assert_eq!(std::fs::read_to_string(dir.join(TRANSIENT_FILE)).expect("new file"), "553\n1042363740\n9801\n");
        assert_eq!(std::fs::read_to_string(dir.join(OLD_TRANSIENT_FILE)).expect("old file kept"), old);
        assert_eq!(carry_old(&dir), None, "once only");
        assert_ne!(TRANSIENT_FILE, OLD_TRANSIENT_FILE);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// H 02:12:43: Gostoc's manager turned 10009514 off through the batch setter and on again in one frame; that is not
    /// a second on. An on in a later frame, or with no batch off, still counts, and the second counted on makes the flag
    /// transient.
    #[test]
    fn note_on_skips_a_same_frame_reassert() {
        let mut l = Learned { loaded: true, ..Learned::default() };
        assert_eq!(learn_on(&mut l, 10_009_514, 1, true), LearnOn::Counted);
        note_batch_off(&mut l, 10_009_514, 7);
        assert_eq!(learn_on(&mut l, 10_009_514, 7, true), LearnOn::Reasserted);
        assert!(!l.transient.contains(&10_009_514));
        assert!(l.batch_offs.is_empty());
        // An off in one frame and the on in the next: a real second on.
        note_batch_off(&mut l, 10_009_514, 8);
        assert_eq!(learn_on(&mut l, 10_009_514, 9, true), LearnOn::NowTransient);
        assert!(l.transient.contains(&10_009_514));
        assert_eq!(learn_on(&mut l, 3269, 9, true), LearnOn::Counted);
        assert_eq!(learn_on(&mut l, 3269, 10, true), LearnOn::NowTransient);
        // The batch offs stay bounded.
        for id in 0..BATCH_OFFS_MAX as u32 {
            note_batch_off(&mut l, id, 11);
        }
        note_batch_off(&mut l, 99_999, 12);
        assert_eq!(l.batch_offs.len(), 1);
    }

    /// Live 2026-12-10, H 23:03:47: Gostoc's 10009549 went on a second time because the talk had switched it on and off, and
    /// was "temporary" from then on, for every later character too; so was the NPC flag 3187.
    #[test]
    fn a_talk_flag_is_never_learned() {
        let mut l = Learned { loaded: true, ..Learned::default() };
        l.talk.insert(10_009_549);
        for frame in 1..5 {
            let on = learnable(&l, 10_009_549, true);
            assert_eq!(learn_on(&mut l, 10_009_549, frame, on), LearnOn::NotCounted);
            let on = learnable(&l, 3_187, true);
            assert_eq!(learn_on(&mut l, 3_187, frame, on), LearnOn::NotCounted);
        }
        assert!(l.transient.is_empty() && !listed(&l, 10_009_549, true) && !listed(&l, 3_187, true));
        // A step's "off, then on" of one frame is still told apart from a change.
        note_batch_off(&mut l, 3_187, 9);
        assert_eq!(learn_on(&mut l, 3_187, 9, false), LearnOn::Reasserted);
        // The switch off: learned, as before.
        assert!(learnable(&l, 10_009_549, false) && learnable(&l, 3_187, false));
    }

    #[test]
    fn a_map_flag_is_still_learned() {
        let mut l = Learned { loaded: true, ..Learned::default() };
        for (frame, want) in [(1, LearnOn::Counted), (2, LearnOn::NowTransient), (3, LearnOn::Counted)] {
            let on = learnable(&l, 1_042_362_217, true);
            assert_eq!(learn_on(&mut l, 1_042_362_217, frame, on), want);
        }
        assert!(listed(&l, 1_042_362_217, true) && listed(&l, 1_042_362_217, false));
    }

    /// An older build's file: NPC quest flags and boss-story flags in it say nothing; Melina's grace talk stays out for good.
    #[test]
    fn the_old_list_loses_npc_and_boss_story_ids() {
        let mut l = Learned { loaded: true, ..Learned::default() };
        l.transient.extend([3_187, 4_705, 9_101, 551, 10_002_703, 1_042_379_208, 9_000]);
        l.never.insert(9_000);
        for id in [3_187, 4_705, 9_101] {
            assert!(!listed(&l, id, true) && listed(&l, id, false), "{id}");
        }
        for id in [551, 10_002_703, 1_042_379_208, 9_000] {
            assert!(listed(&l, id, true), "{id}");
        }
        // A talk of this run set two of them: they are not temporary; the grace talk's still is not shared.
        l.talk.extend([1_042_379_208, 10_002_703, 9_000]);
        assert!(!listed(&l, 1_042_379_208, true) && !listed(&l, 10_002_703, true) && listed(&l, 9_000, true));
    }

    /// The ended event's own number is told by its call site, not by its id: 3187 itself comes from the steps' setter.
    /// Host log 2026-12-07: 4318 came on 2,302 times (event 4842 sets it, the step script 4319 clears it at its start).
    #[test]
    fn a_restart_flag_is_only_a_guests_word_to_the_host() {
        for on in [true, false] {
            assert!(!tells_the_host(4_318, on, Class::Emevd, true, 0), "the host's own never goes out");
            assert!(!tells_the_host(4_828, on, Class::Talk, true, 0));
            assert!(tells_the_host(4_828, on, Class::Talk, false, 1), "the grace a guest sits at, and that it left");
        }
        assert!(tells_the_host(4_318, true, Class::Emevd, true, 1));
        assert!(!tells_the_host(4_318, false, Class::Emevd, true, 1));
        assert!(!tells_the_host(4_318, true, Class::Emevd, false, 1), "the start-up burst");
        assert!(!tells_the_host(4_318, true, Class::NetSynced, true, 1), "the host's own, carried by the game");
        // The time a player lets pass at its grace is refused from another game, a step is not.
        assert!(refuses_misfiled(KIND_STORY, 4_821, false, story_class::own_thing(4_821), None).is_some());
        assert_eq!(refuses_misfiled(KIND_STORY, 3_191, false, story_class::own_thing(3_191), None), None);
    }

    #[test]
    fn an_ended_event_is_no_quest_step() {
        assert!(!RET_EMEVD_NET.contains(&RET_EVENT_ENDED) && !RET_NET_RECEIVED.contains(&RET_EVENT_ENDED));
        assert_eq!(EVENT_ENDED_CALL_OFFSET + EVENT_ENDED_CALL_PROLOGUE.len(), RET_EVENT_ENDED);
    }

    /// Review fix (decision 3): the world mirror's "own script" is this game's event scripts only; a talk script's or an
    /// ObjAct's change is left to the 5 s "recent" rule, and the network receive is never this game's own. The batch
    /// setter's off is told by its return site.
    #[test]
    fn only_event_scripts_count_as_own_script() {
        assert!(own_event_set(2, RET_EMEVD_NET[0]) && own_event_set(2, RET_EMEVD_NET[1]) && own_event_set(2, 0));
        assert!(!own_event_set(3, 0) && !own_event_set(6, 0) && !own_event_set(1, 0));
        assert!(RET_NET_RECEIVED.iter().all(|r| !own_event_set(2, *r)));
        assert!(batch_off(false, RET_EMEVD_NET[1]));
        assert!(!batch_off(true, RET_EMEVD_NET[1]) && !batch_off(false, RET_EMEVD_NET[0]));
    }

    /// The world mirror's own-script test: a change by this game's code at or after the last load mark.
    #[test]
    fn an_own_script_set_counts_only_since_the_load() {
        let mark = std::time::Instant::now();
        let later = mark + std::time::Duration::from_secs(2);
        let earlier = mark.checked_sub(std::time::Duration::from_secs(2));
        assert!(set_since(Some(later), Some(mark)));
        assert!(set_since(Some(mark), Some(mark)));
        if let Some(earlier) = earlier {
            assert!(!set_since(Some(earlier), Some(mark)));
        }
        assert!(set_since(Some(mark), None));
        assert!(!set_since(None, Some(mark)));
    }
}
