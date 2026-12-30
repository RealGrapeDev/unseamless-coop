//! A map only the guest has loaded (docs/plans/2026-12-28/11-a-map-only-the-guest-has-loaded.md, PORT item 196; the pure
//! decisions are `unseamless_core::reward_tail` and `unseamless_core::owner_table`).
//!
//! Static analysis of 2.7.2.0 (read-only). "Is this my world" is one byte for the whole session and never looks at the map, so
//! a script that asks it runs nowhere while the host is somewhere else. Two things follow, and are handled here:
//! - **The reward of a deed** (live switch `guest_script_rewards`). A named enemy's or field boss's script asks last: the
//!   death is waited for on both games, the "dead" flag is set, then only the host's copy gives the item. On a guest that one
//!   question answers "my world" ([`reward_test`], from solo_rules' hook of 1003[14]); items_both sends the lot to the others,
//!   and the lot's own item flag keeps it to one a character, whoever is first.
//! - **The owner table** (live switch `owner_table_release`). `MOM = [CSSessionManager+0x30]`: the owner map's head at +0x8 and
//!   size at +0x10; the list of the members' loaded blocks, head at +0x38 (node: next +0, member id +0x10, set head +0x20, set
//!   size +0x28; set key +0x1C), a node made when the member comes (`0x140C95D20`) and freed when it goes (`0x140C965F0`, from
//!   the member's removal `0x140CB71E0`). The host claims every entry (solo_rules), so the game's own release, made when the
//!   owner unloads a block nobody else has (`0x140C96370` -> `0x140C977A0` -> `0x140C978F0`), never comes for a block it is
//!   not in. An entry nobody has needed for ten seconds gets that same last call, with owner 0.
//!
//! The rest is a log (live switch `guest_alone_watch`): the host names the maps only a guest has, the guest the host-only
//! scripts that ended in each map it had. Together they say what an evening apart loses.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use eldenring::cs::{CSSessionManager, LobbyState};
use unseamless_core::owner_table::{self as table, Held};
use unseamless_core::reward_tail::{self as reward, Tail};

/// `(MOM, &owner id, &block)`: writes the block's owner on this game (0: the entry goes, and the block leaves the own set), and
/// tells every member (packet 0x36). It checks no lobby state itself; its callers ask for the host's.
const SET_OWNER_FOR_ALL_OFFSET: usize = 0x1_40c9_78f0 - 0x1_4000_0000;
const SET_OWNER_FOR_ALL_PROLOGUE: [u8; 19] =
    [0x40, 0x55, 0x56, 0x57, 0x48, 0x8B, 0xEC, 0x48, 0x83, 0xEC, 0x50, 0x48, 0xC7, 0x45, 0xD0, 0xFE, 0xFF, 0xFF, 0xFF];
/// Landmark (not called): "which member has this block loaded", 0 for none. Its bytes read as charted: the member list's
/// layout is the one read here.
const WHO_HAS_BLOCK_OFFSET: usize = 0x1_40c9_77a0 - 0x1_4000_0000;
const WHO_HAS_BLOCK_PROLOGUE: [u8; 16] =
    [0x4C, 0x8B, 0xDC, 0x57, 0x48, 0x83, 0xEC, 0x30, 0x49, 0xC7, 0x43, 0xE8, 0xFE, 0xFF, 0xFF, 0xFF];

fn peek<T: Copy + Default>(addr: usize) -> T {
    crate::patch::field::<T>(addr, 0)
}

// ---- the reward of a deed (guest) ---------------------------------------------------------------------------------------

/// What a script's world tests guard, by (event id, instruction), read once a load.
type Tails = (u32, HashMap<(u32, usize), Option<Tail>>);
static TAILS: Mutex<Option<Tails>> = Mutex::new(None);
const TAILS_MAX: usize = 4096;
static REWARD_LINES: AtomicU64 = AtomicU64::new(0);
const REWARD_LINES_PER_LOAD: u32 = 40;

fn tail_of(id: u32, event: usize, at: usize) -> Option<Tail> {
    let load = crate::world_load::seq();
    let mut guard = TAILS.lock().ok()?;
    let kept = guard.get_or_insert_with(|| (load, HashMap::new()));
    if kept.0 != load {
        *kept = (load, HashMap::new());
    }
    if let Some(tail) = kept.1.get(&(id, at)) {
        return tail.clone();
    }
    // Unreadable: asked again at the next test.
    let (list, entries) = crate::door_watch::whole_script(event)?;
    let tail = reward::tail(&list, &entries, at);
    if kept.1.len() < TAILS_MAX {
        kept.1.insert((id, at), tail.clone());
    }
    tail
}

/// "End if this is another world" (1003[14]) is about to end `event` on this game (solo_rules' hook, the game thread): whether
/// it guards the reward of a deed this guest's copy waited for, so that the copy gives it. Anything unread: the game's answer.
pub(crate) fn reward_test(id: u32, event: usize) -> bool {
    use crate::solo_rules as rules;
    if !rules::live_guest_script_rewards() || !rules::live_items_both() || !rules::live_flag_sync() || !crate::party_view::guest_here() {
        return false;
    }
    // Most scripts ask first of all.
    let Some(at) = crate::door_watch::current_index(event).filter(|at| *at > 0) else { return false };
    let Some(tail) = tail_of(id, event, at) else { return false };
    let params = crate::solo_feel::event_params(event).unwrap_or_default();
    let Some(lots) = tail.lots(&params.0, &params.1) else { return false };
    // A remembrance has its own way to the other players (flag_sync).
    let flag = |lot| if crate::flag_sync::remembrance_lot(lot) { None } else { crate::flag_sync::lot_flag(lot) };
    if !reward::each_given_once(&lots, flag, crate::flag_sync::volatile_synced) {
        return false;
    }
    // "It is dead" goes with the reward: a host that comes here now finds it dead.
    let sent = crate::flag_sync::deed_flags_now(&tail.flags(&params.0, &params.1));
    if crate::door_watch::take_load_line(&REWARD_LINES, crate::world_load::seq(), REWARD_LINES_PER_LOAD, "guest_alone: reward lines") {
        log::info!(
            "guest_alone: event {id} in block {:#x}: reward test answered \"my world\" - lot {lots:?}{}",
            peek::<u32>(event + 0x7c),
            if sent.is_empty() { String::new() } else { format!(", flag {sent:?} sent at once") }
        );
    }
    true
}

// ---- the host-only scripts that ended on this guest (log) ------------------------------------------------------------------

/// One map's host-only scripts that ended here: each started event ([`Started`]) once, however often a rest starts it again.
struct Ended {
    block: u32,
    first: Instant,
    events: Vec<Started>,
}
/// A started event: its id, its slot and the parameters it was started with. Every copy of a common event has the slot 65535 (all
/// 543 lines of the guest log of 2026-12-10), so only its parameters tell the twelve named enemies of a map apart; a rest starts
/// each with the same ones again.
type Started = (u32, u16, Vec<u8>);
static ENDED: Mutex<Vec<Ended>> = Mutex::new(Vec::new());
const ENDED_BLOCKS_MAX: usize = 256;
const ENDED_EVENTS_MAX: usize = 1024;
/// A map this young may still be loading: its block is not among the loaded ones yet.
const ENDED_SETTLE: Duration = Duration::from_secs(5);
static ENDED_LINES: AtomicU32 = AtomicU32::new(0);
const ENDED_LINES_MAX: u32 = 300;

/// "End if this is another world" ends `event` on this guest (solo_rules' hook, the game thread).
pub(crate) fn host_only_ended(id: u32, slot: u16, event: usize, block: u32) {
    if block == u32::MAX || !crate::solo_rules::live_guest_alone_watch() || !crate::party_view::guest_here() {
        return;
    }
    let Ok(mut ended) = ENDED.try_lock() else { return };
    let k = match ended.iter().position(|e| e.block == block) {
        Some(k) => k,
        None if ended.len() < ENDED_BLOCKS_MAX => {
            ended.push(Ended { block, first: Instant::now(), events: Vec::new() });
            ended.len() - 1
        }
        None => return,
    };
    let params = crate::solo_feel::event_params(event).map(|p| p.1).unwrap_or_default();
    note_ended(&mut ended[k].events, (id, slot, params));
}

/// One more started event, once (pure).
fn note_ended(events: &mut Vec<Started>, one: Started) {
    if events.len() < ENDED_EVENTS_MAX && !events.contains(&one) {
        events.push(one);
    }
}

/// A map's line (pure).
fn ended_text(block: u32, events: &[Started]) -> String {
    let mut ids: Vec<u32> = Vec::new();
    for (id, ..) in events {
        if !ids.contains(id) {
            ids.push(*id);
        }
    }
    let more = if ids.len() > 12 { format!(" and {} more ids", ids.len() - 12) } else { String::new() };
    let first: Vec<String> = ids.iter().take(12).map(u32::to_string).collect();
    format!("guest_alone: block {block:#x}: {} host-only scripts ended ({}{more})", events.len(), first.join(", "))
}

/// Whether a map is among the loaded blocks (its sub-blocks and tile variants are the same map).
fn is_loaded(block: u32, loaded: &[u32]) -> bool {
    use unseamless_core::temp_flags::map_of;
    loaded.contains(&block) || map_of(block).is_some_and(|m| loaded.iter().any(|l| map_of(*l) == Some(m)))
}

/// The lines of the maps that were left (all of them once the session is over).
fn ended_lines(in_session: bool) {
    let Ok(mut ended) = ENDED.try_lock() else { return };
    if ended.is_empty() {
        return;
    }
    let loaded = if in_session { crate::solo_rules::loaded_blocks_cached().filter(|l| !l.is_empty()) } else { None };
    if in_session && loaded.is_none() {
        return;
    }
    ended.retain(|e| {
        let stays = loaded.as_ref().is_some_and(|l| e.first.elapsed() < ENDED_SETTLE || is_loaded(e.block, l));
        if !stays && crate::door_watch::take_line(&ENDED_LINES, ENDED_LINES_MAX, "guest_alone: ended script lines") {
            log::info!("{}", ended_text(e.block, &e.events));
        }
        stays
    });
}

// ---- the owner table (host) --------------------------------------------------------------------------------------------

/// The table, the loaded blocks and the members' lists at one moment.
struct Look {
    mom: usize,
    me: u64,
    owners: Vec<(u32, u64)>,
    loaded: Vec<u32>,
    lists: Vec<(u64, Vec<u32>)>,
}

/// The host's waits between its looks.
#[derive(Default)]
struct Watch {
    last: Option<Instant>,
    dead: Held,
    alone: Held,
    /// The guest's own maps as last said, and since when there has been one (ms).
    said: Vec<u32>,
    alone_since: Option<u64>,
    lines: u32,
    full_said: bool,
}
static WATCH: Mutex<Option<Watch>> = Mutex::new(None);
static CODE_WARNED: AtomicBool = AtomicBool::new(false);
const LOOK_EVERY: Duration = Duration::from_secs(1);
const ALONE_LINES: u32 = 60;
/// More members, or blocks in one member's list, than a session of the game can have: the walk went wrong.
const MEMBERS_MAX: usize = 16;
const LIST_MAX: usize = 256;

/// The blocks of one member's set: an MSVC `std::set` (head's parent is the root; node +0 left, +8 parent, +0x10 right, +0x19
/// is-nil, key +0x1C). None when the walk does not find as many as the set says it has.
fn block_set(head: usize, size: usize) -> Option<Vec<u32>> {
    if head < 0x10000 || size > LIST_MAX {
        return None;
    }
    let mut blocks = Vec::with_capacity(size);
    let mut stack = vec![peek::<usize>(head + 0x8)];
    while let Some(node) = stack.pop() {
        if node < 0x10000 || node == head || peek::<u8>(node + 0x19) != 0 {
            continue;
        }
        if blocks.len() >= size {
            return None;
        }
        blocks.push(peek::<u32>(node + 0x1c));
        stack.push(peek::<usize>(node));
        stack.push(peek::<usize>(node + 0x10));
    }
    (blocks.len() == size).then_some(blocks)
}

/// Every member's list of loaded blocks.
fn member_lists(mom: usize) -> Option<Vec<(u64, Vec<u32>)>> {
    let head = peek::<usize>(mom + 0x38);
    if head < 0x10000 {
        return None;
    }
    let mut lists = Vec::new();
    let mut node = peek::<usize>(head);
    while node != head {
        if node < 0x10000 || lists.len() >= MEMBERS_MAX {
            return None;
        }
        lists.push((peek::<u64>(node + 0x10), block_set(peek::<usize>(node + 0x20), peek::<usize>(node + 0x28))?));
        node = peek::<usize>(node);
    }
    Some(lists)
}

/// One look on the host. None: something is not readable, this game is loading, or a guest has no block at all in its list (it
/// is joining or loading, and what it had is not known).
fn look(base: usize) -> Option<Look> {
    let loaded = crate::solo_rules::loaded_blocks_cached().filter(|l| !l.is_empty())?;
    let me = crate::solo_rules::host_owner_id(base)?;
    let (mom, guests) = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        let guests: Vec<u64> = s.players.iter().filter(|p| !p.is_local_player).map(|p| p.base.steam_id).collect();
        (peek::<usize>(s as *const CSSessionManager as usize + 0x30), guests)
    })?;
    if mom < 0x10000 {
        return None;
    }
    let owners = crate::solo_rules::owner_pairs(mom + 0x8);
    if owners.len() != peek::<usize>(mom + 0x10) {
        return None;
    }
    let lists = member_lists(mom)?;
    let known = |g: &u64| lists.iter().any(|(id, l)| id == g && !l.is_empty());
    guests.iter().all(known).then_some(Look { mom, me, owners, loaded, lists })
}

fn code_ok(base: usize) -> bool {
    let ok = crate::door_watch::code_matches(base + SET_OWNER_FOR_ALL_OFFSET, &SET_OWNER_FOR_ALL_PROLOGUE)
        && crate::door_watch::code_matches(base + WHO_HAS_BLOCK_OFFSET, &WHO_HAS_BLOCK_PROLOGUE);
    if !ok && !CODE_WARNED.swap(true, Ordering::Relaxed) {
        log::warn!("guest_alone: the owner table's code differs; its entries stay until the session ends");
    }
    ok
}

/// Twice a second on the game thread, after solo_rules' own look at the owner table.
pub(crate) fn tick(base: usize, lobby: Option<LobbyState>) {
    ended_lines(crate::party_view::guest_here());
    let Ok(mut guard) = WATCH.lock() else { return };
    if lobby != Some(LobbyState::Host) {
        *guard = None;
        return;
    }
    let (release, watch) = (crate::solo_rules::live_owner_table_release(), crate::solo_rules::live_guest_alone_watch());
    if !(release || watch) {
        return;
    }
    let w = guard.get_or_insert_with(Watch::default);
    if w.last.is_some_and(|t| t.elapsed() < LOOK_EVERY) || !code_ok(base) {
        return;
    }
    w.last = Some(Instant::now());
    let Some(look) = look(base) else {
        w.dead.forget();
        w.alone.forget();
        return;
    };
    let now = now_ms();
    if release {
        release_dead(base, w, &look, now);
    }
    if watch {
        say_alone(w, &look, now);
    }
}

fn now_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn release_dead(base: usize, w: &mut Watch, look: &Look, now: u64) {
    let dead = table::dead(&look.owners, look.me, &look.loaded, &look.lists);
    let due = table::due(&mut w.dead, &dead, now);
    // SAFETY: the byte-checked function above, called as the game's own unload calls it for a block nobody has (`0x140C964D1`:
    // rcx the block-owner manager, rdx a pointer to the owner id 0, r8 a pointer to the block id), on the game thread, by the
    // host of a live session (`look` just read its manager).
    let set_owner: extern "win64" fn(usize, *const u64, *const u32) = unsafe { std::mem::transmute(base + SET_OWNER_FOR_ALL_OFFSET) };
    for block in &due {
        set_owner(look.mom, &0u64, block);
    }
    if !due.is_empty() {
        let blocks: Vec<String> = due.iter().map(|b| format!("{b:#x}")).collect();
        log::info!(
            "solo_rules: owner table: {} dead entries released ({}), {} left",
            due.len(),
            blocks.join(", "),
            peek::<usize>(look.mom + 0x10)
        );
    }
    if look.owners.len() >= table::NEARLY_FULL && !std::mem::replace(&mut w.full_said, true) {
        log::warn!("solo_rules: owner table at {} of {}", look.owners.len(), table::ROOM);
    }
}

fn say_alone(w: &mut Watch, look: &Look, now: u64) {
    // The larger open-world tiles hold no scripts; the small ones say where the guest is.
    let mut only = table::only_guest(&look.lists, look.me, &look.loaded);
    only.retain(|b| unseamless_core::temp_flags::map_of(*b).is_some());
    let held = w.alone.look(&only, now);
    let mut alone: Vec<u32> = held.iter().map(|(b, _)| *b).collect();
    alone.sort_unstable();
    if alone == w.said {
        return;
    }
    let since = *w.alone_since.get_or_insert_with(|| held.iter().map(|(_, at)| *at).min().unwrap_or(now));
    w.lines += 1;
    if w.lines <= ALONE_LINES {
        log::info!("{}", alone_text(&alone, now.saturating_sub(since) / 1000));
    }
    if alone.is_empty() {
        w.alone_since = None;
    }
    w.said = alone;
}

/// The host's line (pure).
fn alone_text(alone: &[u32], secs: u64) -> String {
    if alone.is_empty() {
        return format!("guest_alone: no block is only the guest's any more - after {secs} s");
    }
    let first: Vec<String> = alone.iter().take(6).map(|b| format!("{b:#x}")).collect();
    format!("guest_alone: only the guest has {} blocks ({}) - since {secs} s", alone.len(), first.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_left_is_said_with_its_scripts() {
        // Two named enemies' copies of one common event, a map event, and a rest that starts all of them again.
        let mut events = Vec::new();
        for _ in 0..2 {
            for enemy in [1u32, 2] {
                note_ended(&mut events, (90_005_300, u16::MAX, enemy.to_le_bytes().to_vec()));
            }
            note_ended(&mut events, (10_002_500, 0, Vec::new()));
        }
        assert_eq!(ended_text(0x0A00_0000, &events), "guest_alone: block 0xa000000: 3 host-only scripts ended (90005300, 10002500)");
        let many: Vec<Started> = (0..14).map(|k| (k, 0, Vec::new())).collect();
        assert!(ended_text(0x0A00_0000, &many).ends_with("10, 11 and 2 more ids)"));
        assert!(is_loaded(0x3C2C_3500, &[0x3C2C_3510]), "a tile's variant is the same map");
        assert!(!is_loaded(0x3C2C_3500, &[0x3C2C_3600, 0x3C09_0902]));
    }

    #[test]
    fn the_hosts_line_counts_the_blocks_and_names_six() {
        let blocks: Vec<u32> = (0..8).map(|k| 0x3C2C_3500 + (k << 8)).collect();
        let text = alone_text(&blocks, 12);
        assert!(text.starts_with("guest_alone: only the guest has 8 blocks (0x3c2c3500, ") && text.ends_with(") - since 12 s"));
        assert_eq!(text.matches("0x").count(), 6);
        assert_eq!(alone_text(&[], 40), "guest_alone: no block is only the guest's any more - after 40 s");
    }

    /// A member's set as the game lays it out: the head's parent is the root, a nil child is the head.
    #[test]
    fn a_members_blocks_are_read_only_when_all_are_there() {
        #[repr(C)]
        #[derive(Default)]
        struct Node {
            left: usize,
            parent: usize,
            right: usize,
            color: u8,
            nil: u8,
            pad: [u8; 2],
            key: u32,
        }
        let mut nodes: Vec<Node> = (0..4).map(|_| Node::default()).collect();
        let at: Vec<usize> = nodes.iter().map(|n| n as *const Node as usize).collect();
        nodes[0] = Node { left: at[2], parent: at[1], right: at[3], nil: 1, ..Node::default() };
        nodes[1] = Node { left: at[2], parent: at[0], right: at[3], key: 20, ..Node::default() };
        nodes[2] = Node { left: at[0], parent: at[1], right: at[0], key: 10, ..Node::default() };
        nodes[3] = Node { left: at[0], parent: at[1], right: at[0], key: 30, ..Node::default() };
        assert_eq!(std::mem::offset_of!(Node, key), 0x1C);
        let mut blocks = block_set(at[0], 3).unwrap();
        blocks.sort_unstable();
        assert_eq!(blocks, vec![10, 20, 30]);
        assert_eq!(block_set(at[0], 2), None, "more than the set says");
        assert_eq!(block_set(at[0], 4), None, "fewer");
        nodes[0].parent = at[0];
        assert_eq!(block_set(at[0], 0), Some(Vec::new()));
    }
}
