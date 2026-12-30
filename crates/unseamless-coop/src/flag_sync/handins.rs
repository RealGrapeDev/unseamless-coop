//! Quest hand-ins together (docs/NPC-STEPS-AND-HANDINS-PLAN.md Part 2, 2026-12-03, live switch `handins_together`).
//! Owner: "when the host gives items to NPCs like that for a quest it could take them from the Guest if the guest is on
//! the same step / also has the item ... if the guest doesn't have the item but the host does it won't let them
//! continue unless the guest goes and grabs the item or the guest leaves".
//!
//! Static, 2.7.2.0 (research handin-items.md):
//! - the NPC offers a hand-in only if its talk script's "player has N of item" condition (talk function 47) passes; it
//!   counts with `0x14024C1B0(EquipInventoryData*, const u32* item) -> i32`, called from the talk code at one place
//!   (return `0x140EA5425`, byte-checked); menus and shops call it elsewhere and are left alone;
//! - the hand-in is talk command 52: the direct give `0x1405EBC80(category, id, -n)` (flag_sync's give hook).
//!
//! Each game sends its counts of the hand-in items and its step at each item's NPC (the NPC block's flags 0-17, read in
//! its own world) every few seconds and on a change. While this player talks to an NPC about a hand-in item, every other
//! game at the same step with fewer of it lowers the count the condition sees (0 when it has none): the hand-in waits,
//! with a notice. At another step, or alone, the game's own answer stands. A hand-in made takes the same number from
//! every other game at the same step that holds the item (the step itself follows through npc_steps.rs).

use std::time::{Duration, Instant};

use super::*;

/// `Progress` kind: this game's count of a hand-in item (`id` = goods id, `who` = "name|count|mask|block").
pub(super) const KIND_HANDIN_COUNT: u8 = 30;
/// `Progress` kind: a hand-in made (`id` = goods id, `who` = "name|category|n|block|mask before").
pub(super) const KIND_HANDIN: u8 = 31;

const COUNT_OFFSET: usize = 0x1_4024_c1b0 - 0x1_4000_0000;
const COUNT_PROLOGUE: [u8; 18] = [0x40, 0x56, 0x57, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x40, 0x48, 0xC7, 0x44, 0x24, 0x20, 0xFE, 0xFF, 0xFF, 0xFF];
/// Return rva of the talk condition's count call (`call 0x14024C1B0` at `0x140EA5420`).
const RET_TALK_COUNT: usize = 0xEA_5425;
/// `[[GameDataMan]+8]` = the main PlayerGameData; its inventory (EquipInventoryData) at +0x2B0+0x158.
const GAME_DATA_MAN_OFFSET: usize = 0x1_43d6_4fb8 - 0x1_4000_0000;
const INVENTORY: usize = 0x2B0 + 0x158;
/// The goods category (item id nibble 4, shifted).
const GOODS: u32 = 0x4000_0000;
/// Known hand-ins (DATA): Rya's Necklace (Rya 3420), the Academy Glintstone Keys (Thops 3800), Deathroot (Gurranq 3640),
/// the Seedbed Curse (the Dung Eater 4240). More are learned from every hand-in seen (`handin-items.txt`).
const SEED: [(u32, u32); 5] = [(8136, 3420), (8109, 3800), (8174, 3800), (2090, 3640), (8193, 4240)];
/// An NPC's step: its block's flags 0-17 (18 scratch, 19 the management event's).
const MASK_BITS: u32 = 18;
const POLL: Duration = Duration::from_secs(1);
const RESEND: Duration = Duration::from_secs(6);
/// Another game's counts count while this fresh.
const FRESH: Duration = Duration::from_secs(20);
const NOTICE_EVERY: Duration = Duration::from_secs(30);
/// A hand-in's NPC: the next talk flag set in an NPC block this soon after it.
const LEARN_WINDOW: Duration = Duration::from_secs(2);

struct Partner {
    name: String,
    at: Instant,
    /// goods -> (count, step mask).
    items: HashMap<u32, (i32, u32)>,
}

#[derive(Default)]
struct State {
    loaded: bool,
    /// goods -> its NPC's block.
    items: HashMap<u32, u32>,
    /// This game's last poll: goods -> (count, step mask).
    own: HashMap<u32, (i32, u32)>,
    sent: HashMap<u32, (i32, u32)>,
    polled: Option<Instant>,
    resent: Option<Instant>,
    partners: HashMap<u64, Partner>,
    learning: Option<(u32, Instant)>,
    noticed: HashMap<u32, Instant>,
    notice: Option<String>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static HOOKED: AtomicBool = AtomicBool::new(false);
static LEARNING: AtomicBool = AtomicBool::new(false);
static ANSWER_LOGS: AtomicU32 = AtomicU32::new(0);

fn live() -> bool {
    crate::solo_rules::live_handins_together()
}

fn items_file() -> Option<std::path::PathBuf> {
    Some(crate::logger::active_log_dir()?.parent()?.join("handin-items.txt"))
}

/// An item each player gives a merchant for itself (docs/plans/2026-12-28/13, live switch `story_flags_kept`): a bell bearing, a
/// scroll, a prayer book. Never a quest hand-in here, also when this file or a partner learned it as one.
fn each_its_own(goods: u32) -> bool {
    crate::solo_rules::live_story_flags_kept() && story_class::hand_in_goods(goods)
}

fn npc_block_of(id: u32) -> Option<u32> {
    (3_100..5_000).contains(&id).then(|| id - (id - 3_100) % 20)
}

fn loaded(s: &mut State) -> &mut State {
    if !s.loaded {
        s.loaded = true;
        s.items.extend(SEED);
        let text = items_file().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        for line in text.lines() {
            let mut v = line.split_whitespace().filter_map(|t| t.parse::<u32>().ok());
            if let (Some(goods), Some(block)) = (v.next(), v.next())
                && npc_block_of(block) == Some(block)
            {
                s.items.entry(goods).or_insert(block);
            }
        }
    }
    s
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    let mut guard = STATE.lock().ok()?;
    Some(f(loaded(guard.get_or_insert_with(State::default))))
}

fn remember(goods: u32, block: u32, from: &str) {
    log::info!("flag_sync: item {goods} is a hand-in at the NPC of flags {block}-{} (learned from {from})", block + 19);
    if let Some(path) = items_file() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{goods} {block}");
        }
    }
}

/// This player's count of a goods item (the game's own count; our call's return address is outside the talk code, so
/// the hook leaves it alone).
fn count(goods: u32) -> Option<i32> {
    let base = BASE.load(Ordering::Relaxed);
    if !HOOKED.load(Ordering::Relaxed) || base == 0 {
        return None;
    }
    let pgd = peek::<usize>(peek::<usize>(base + GAME_DATA_MAN_OFFSET) + 8);
    if pgd < 0x10000 {
        return None;
    }
    let item = GOODS | goods;
    // SAFETY: the byte-checked inventory count (rcx EquipInventoryData of the live main PlayerGameData, rdx &item) ->
    // i32, read only, on the game thread.
    Some(unsafe { std::mem::transmute::<usize, extern "win64" fn(usize, *const u32) -> i32>(base + COUNT_OFFSET)(pgd + INVENTORY, &item) })
}

/// The step of the NPC of `block` in this character's own world (a guest reads its own world with the home getter).
fn mask(block: u32) -> Option<u32> {
    let own = world_type() == 0;
    let mut m = 0;
    for bit in 0..MASK_BITS {
        let id = block + bit;
        let on = if own { flag_value(id) } else { home_value(id) }?;
        m |= u32::from(on) << bit;
    }
    Some(m)
}

/// What the talk condition sees: this player's count, lowered to the smallest count of the other games at the same
/// step. Returns it and the index of the partner that lowered it.
fn together(own: i32, my_mask: u32, partners: &[(i32, u32)]) -> (i32, Option<usize>) {
    let mut answer = (own, None);
    for (i, &(count, mask)) in partners.iter().enumerate() {
        if mask == my_mask && count < answer.0 {
            answer = (count.max(0), Some(i));
        }
    }
    answer
}

/// The talk condition's count (the count hook, talk call only).
fn answer(item: u32, own: i32) -> i32 {
    if item & 0xF000_0000 != GOODS || own <= 0 || !live() || !in_session() {
        return own;
    }
    let goods = item & 0x0FFF_FFFF;
    let Ok(mut guard) = STATE.try_lock() else {
        return own;
    };
    let Some(s) = guard.as_mut() else {
        return own;
    };
    if !s.items.contains_key(&goods) || each_its_own(goods) {
        return own;
    }
    let Some(&(_, my_mask)) = s.own.get(&goods) else {
        return own;
    };
    let fresh: Vec<(&String, (i32, u32))> =
        s.partners.values().filter(|p| p.at.elapsed() < FRESH).filter_map(|p| p.items.get(&goods).map(|v| (&p.name, *v))).collect();
    let counts: Vec<(i32, u32)> = fresh.iter().map(|(_, v)| *v).collect();
    let (seen, by) = together(own, my_mask, &counts);
    if let Some(i) = by {
        let name = fresh[i].0.clone();
        let due = s.noticed.get(&goods).is_none_or(|t| t.elapsed() >= NOTICE_EVERY);
        if due {
            s.noticed.insert(goods, Instant::now());
            log::info!("flag_sync: hand-in check for item {goods}: this player has {own}, {name} has {seen} at the same step — the NPC sees {seen}");
            if seen == 0 {
                s.notice = Some(format!("{name} doesn't have the item this NPC wants yet — hand it in together once they have it"));
            }
        }
    } else if ANSWER_LOGS.fetch_add(1, Ordering::Relaxed) < 20 {
        log::info!("flag_sync: hand-in check for item {goods}: this player has {own}; nobody at the same step has fewer");
    }
    seen
}

fn gate_count(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    let ret = call_original(r, ori);
    let base = BASE.load(Ordering::Relaxed);
    if r.rsp == 0 || peek::<usize>(r.rsp as usize).wrapping_sub(base) != RET_TALK_COUNT {
        return ret as usize;
    }
    let own = ret as i32;
    match catch_unwind(AssertUnwindSafe(|| answer(peek::<u32>(r.rdx as usize), own))) {
        Ok(seen) if seen != own => seen as u32 as usize,
        _ => ret as usize,
    }
}

/// Hook the count (install, after the give hook).
pub(super) fn install(base: usize) {
    let site = base + COUNT_OFFSET;
    let call = base + RET_TALK_COUNT - 5;
    let talk_calls_it = crate::patch::call_target(call) == Some(site);
    if !code_reads(site, &COUNT_PROLOGUE) || !talk_calls_it {
        log::warn!("flag_sync: the inventory count or its talk call moved; hand-ins stay each player's own");
        return;
    }
    // SAFETY: a byte-verified function entry with no relative instruction in its first 18 bytes; the body forwards to
    // the original and changes only the talk call's answer.
    match unsafe { crate::hook::place_retn("handins: COUNT_OFFSET", site, gate_count, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            HOOKED.store(true, Ordering::Relaxed);
            log::info!("flag_sync: inventory count hooked at {site:#x} (quest hand-ins together)");
        }
        Err(e) => log::error!("flag_sync: hooking the inventory count failed: {e:?}"),
    }
}

/// An NPC's conversation took `n` of an item from this player (flag_sync's give hook; solo play too).
pub(super) fn handed_in(category: i32, id: i32, n: i32) {
    if category as u32 != GOODS || id <= 0 || n <= 0 {
        return;
    }
    let goods = id as u32;
    if each_its_own(goods) {
        return;
    }
    let session = in_session() && live();
    let _ = with_state(|s| match s.items.get(&goods).copied() {
        None => {
            s.learning = Some((goods, Instant::now()));
            LEARNING.store(true, Ordering::Relaxed);
        }
        Some(block) if session => {
            let Some(&(_, before)) = s.own.get(&goods) else {
                return;
            };
            log::info!("flag_sync: handed in item {goods} x{n} at the NPC of flags {block}-{} — the others at this step hand theirs in too", block + 19);
            crate::progress::report(KIND_HANDIN, goods, format!("{}|{category}|{n}|{block}|{before}", own_name()));
        }
        Some(_) => {}
    });
}

/// A flag turned on (flag_sync's setter hook): the first talk flag of an NPC block after an unknown hand-in names its NPC.
pub(super) fn flag_on(id: u32, tag: usize) {
    if !LEARNING.load(Ordering::Relaxed) {
        return;
    }
    let Some(block) = npc_block_of(id).filter(|_| peek::<u8>(tag) == 3) else {
        return;
    };
    LEARNING.store(false, Ordering::Relaxed);
    let learned = with_state(|s| match s.learning.take() {
        Some((goods, at)) if at.elapsed() <= LEARN_WINDOW => {
            s.items.insert(goods, block);
            Some(goods)
        }
        _ => None,
    })
    .flatten();
    if let Some(goods) = learned {
        remember(goods, block, "a hand-in");
    }
}

/// Per frame (flag_sync's tick): this game's counts and steps, sent on a change and every few seconds.
pub(super) fn tick() {
    let session = in_session();
    let due = with_state(|s| {
        if let Some(text) = s.notice.take() {
            notice(text);
        }
        if s.learning.is_some_and(|(_, t)| t.elapsed() > LEARN_WINDOW) {
            s.learning = None;
            LEARNING.store(false, Ordering::Relaxed);
        }
        if !session {
            s.partners.clear();
            s.sent.clear();
            s.resent = None;
        }
        if !session || !live() || !HOOKED.load(Ordering::Relaxed) || s.polled.is_some_and(|t| t.elapsed() < POLL) {
            return None;
        }
        s.polled = Some(Instant::now());
        Some(s.items.iter().map(|(g, b)| (*g, *b)).collect::<Vec<_>>())
    })
    .flatten();
    let Some(items) = due else {
        return;
    };
    let mut masks: HashMap<u32, Option<u32>> = HashMap::new();
    let now: Vec<(u32, u32, i32, u32)> = items
        .into_iter()
        .filter_map(|(goods, block)| {
            let m = *masks.entry(block).or_insert_with(|| mask(block));
            Some((goods, block, count(goods)?, m?))
        })
        .collect();
    let name = own_name();
    let _ = with_state(|s| {
        let all = s.resent.is_none_or(|t| t.elapsed() >= RESEND);
        if all {
            s.resent = Some(Instant::now());
        }
        for (goods, block, c, m) in now {
            s.own.insert(goods, (c, m));
            if all || s.sent.get(&goods) != Some(&(c, m)) {
                s.sent.insert(goods, (c, m));
                crate::progress::report(KIND_HANDIN_COUNT, goods, format!("{name}|{c}|{m}|{block}"));
            }
        }
    });
}

/// Another game's count of a hand-in item.
pub(super) fn on_count(e: &crate::progress::ProgressEvent) {
    let mut parts = e.who.rsplitn(4, '|');
    let (Some(block), Some(m), Some(c), Some(name)) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return;
    };
    let (Ok(block), Ok(m), Ok(c)) = (block.parse::<u32>(), m.parse::<u32>(), c.parse::<i32>()) else {
        return;
    };
    // Review of build 23: the sender's copy may not be in this game's world yet (learned before a line prints it).
    crate::privacy::learn_name(name);
    let new_item = with_state(|s| {
        let p = s.partners.entry(e.from).or_insert_with(|| Partner { name: name.to_string(), at: Instant::now(), items: HashMap::new() });
        p.name = name.to_string();
        p.at = Instant::now();
        p.items.insert(e.id, (c, m));
        if npc_block_of(block) == Some(block) && !s.items.contains_key(&e.id) && !each_its_own(e.id) {
            s.items.insert(e.id, block);
            return true;
        }
        false
    })
    .unwrap_or(false);
    if new_item {
        remember(e.id, block, name);
    }
}

/// Another game's hand-in: this player's copy goes too, if this game is at the step the talker was at and holds it.
pub(super) fn on_handin(e: &crate::progress::ProgressEvent) {
    let mut parts = e.who.rsplitn(5, '|');
    let (Some(before), Some(block), Some(n), Some(category), Some(name)) =
        (parts.next(), parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return;
    };
    let (Ok(before), Ok(block), Ok(n), Ok(category)) = (before.parse::<u32>(), block.parse::<u32>(), n.parse::<i32>(), category.parse::<i32>())
    else {
        return;
    };
    // Review of build 23: as in on_count.
    crate::privacy::learn_name(name);
    let goods = e.id;
    if !live() || category as u32 != GOODS || npc_block_of(block) != Some(block) || n <= 0 || each_its_own(goods) {
        log::info!("flag_sync: {name} handed in item {goods} — not taken here (switch off, not a quest item, or one each player hands in for itself)");
        return;
    }
    // The step before this frame's messages (a step message may have moved it already) or now.
    let cached = with_state(|s| s.own.get(&goods).map(|v| v.1)).flatten();
    let same = cached == Some(before) || mask(block) == Some(before);
    if !same {
        log::info!("flag_sync: {name} handed in item {goods}; this player is at another step with that NPC — their copy stays");
        return;
    }
    let held = count(goods).unwrap_or(0);
    let take = n.min(held);
    if take <= 0 {
        log::info!("flag_sync: {name} handed in item {goods}; this player holds none");
        return;
    }
    give_item(category, goods as i32, -take);
    notice(format!("{name} handed an item to an NPC — your copy went with it, the quest moves on for both of you"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partner_at_the_same_step_with_fewer_lowers_the_count() {
        // The partner has none at the same step: the NPC sees 0.
        assert_eq!(together(1, 0b101, &[(0, 0b101)]), (0, Some(0)));
        // At another step: this player's own answer.
        assert_eq!(together(1, 0b101, &[(0, 0b111)]), (1, None));
        // Stackables: the smallest count.
        assert_eq!(together(5, 1, &[(3, 1), (4, 1)]), (3, Some(0)));
        assert_eq!(together(2, 1, &[(9, 1)]), (2, None));
        // Alone.
        assert_eq!(together(1, 1, &[]), (1, None));
    }

    #[test]
    fn npc_blocks_are_twenty_flags_from_3100() {
        assert_eq!(npc_block_of(3427), Some(3420));
        assert_eq!(npc_block_of(4240), Some(4240));
        assert_eq!(npc_block_of(4259), Some(4240));
        assert_eq!(npc_block_of(5000), None);
        assert!(SEED.iter().all(|&(_, b)| npc_block_of(b) == Some(b)));
    }
}
