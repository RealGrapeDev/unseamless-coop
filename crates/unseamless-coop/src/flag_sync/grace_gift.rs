//! The grace menu's gives are not NPC gifts (docs/plans/2026-12-06/13-session-side-fixes.md item 1, live switch
//! `no_grace_gift_copy`).
//!
//! Live (build 21, H:39391-39394): a Golden Seed used at a grace took goods 10010 x-1 and gave goods 1001 x1 through the
//! direct give, called from talk command 52 (return rva 0xEA9CF5) exactly like an NPC's gift; the mod copied the 1001 to
//! the other player (each seed gave the other player a free flask item). The grace menu is a talk script.
//!
//! Static (2.7.2.0): the TalkScript constructor `0x140EA2220` builds the talk environment `CS::CSEzStateTalkEnv` (its
//! +0x10 = the talk ESD id) and the command executor `CS::CSEzStateTalkEvent` (vtable `0x142C050C8`, used by that
//! constructor only; its +0x08 = the TalkScript, +0x10 = the talk instance, +0x18 = the talk ESD id). The executor's
//! command function (its vtable slot 1, `0x140EA87F0`) runs talk command 52; by the time it calls the give it has
//! reused the register that held the executor, so the give cannot see which talk runs. A hook at the command
//! function's entry remembers the executor (game thread), and the give reads its ESD id. A grace's ESD id is learned
//! from solo_rules' talk question hook: a script that asks a grace question (env 37 / 38) is a grace's.

use std::cell::Cell;
use std::sync::atomic::AtomicI32;


use super::*;

/// The talk command executor's command function (`CS::CSEzStateTalkEvent` vtable slot 1; `rcx` = the executor). Its
/// talk command 52 case calls the direct give (return rva [`RET_TALK_GIVE_DIRECT`]).
const TALK_EVENT_RUN_OFFSET: usize = 0x1_40ea_87f0 - 0x1_4000_0000;
/// Its first 18 bytes: it saves the stack pointer, pushes seven registers and sets up its frame pointer. ilhook moves
/// the first 14 (they end on an instruction boundary); all 18 are checked.
const TALK_EVENT_RUN_PROLOGUE: [u8; 18] =
    [0x48, 0x8B, 0xC4, 0x55, 0x56, 0x57, 0x41, 0x54, 0x41, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0x68, 0xB8];
/// The executor's vtable (RTTI `CS::CSEzStateTalkEvent`).
const TALK_EVENT_VTABLE_OFFSET: usize = 0x1_42c0_50c8 - 0x1_4000_0000;
/// The executor's talk ESD id (dword; the constructor stores its ESD id argument there).
const TALK_EVENT_ESD: usize = 0x18;
/// The direct give's goods category (the same as handins.rs).
const GOODS_CATEGORY: u32 = 0x4000_0000;

/// The goods a grace menu hands out (inferred from their ids, not checked in the param table; only 1001 was seen live):
/// Flask of Crimson Tears 1000-1025 and Flask of Cerulean Tears 1050-1075 (their charge and potency rows), the Flask of
/// Wondrous Physick 250-251. No base-game NPC conversation is known to give one of them (not checked in the talk
/// scripts), so the guard holds for every talk give.
pub(super) const GRACE_GOODS: [(i32, i32); 3] = [(1000, 1025), (1050, 1075), (250, 251)];
/// The goods the grace menu takes for a flask upgrade: Golden Seed 10010 (live, H:39391) and Sacred Tear 10020 (inferred
/// from its id). A talk TAKE of one of them is the grace's (not a hand-in) while the talk is not known; a talk give of
/// them is judged as any other. Applied with the goods guard (`grace_goods` not empty, i.e. `no_grace_gift_copy` on).
const GRACE_TAKES: [i32; 2] = [10010, 10020];

/// What the direct give hook does with a give (pure decision, [`gift_copy`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Copy {
    /// An NPC's conversation gave it: copied to the other players (with `npc_item_gifts`).
    Send,
    /// The grace menu gave or took it: not copied, not a hand-in.
    NotGrace,
    /// A talk script took it (a hand-in): never copied.
    HandIn,
    /// Not a talk give (an event script, this mod, another caller): logged only.
    Other,
}

/// What becomes of a direct give (pure). `goods_id` is the goods id (-1 for another category); `grace_talk` is whether
/// the talk running the give is a grace's (None: not known); `grace_goods` are inclusive id ranges ([`GRACE_GOODS`]).
pub(super) fn gift_copy(caller: usize, qty: i32, goods_id: i32, grace_talk: Option<bool>, grace_goods: &[(i32, i32)]) -> Copy {
    if caller != RET_TALK_GIVE_DIRECT {
        return Copy::Other;
    }
    let grace_item = goods_id >= 0 && grace_goods.iter().any(|&(lo, hi)| (lo..=hi).contains(&goods_id));
    let grace_take = qty < 0 && !grace_goods.is_empty() && GRACE_TAKES.contains(&goods_id);
    if grace_talk == Some(true) || grace_item || grace_take {
        Copy::NotGrace
    } else if qty <= 0 {
        Copy::HandIn
    } else {
        Copy::Send
    }
}

/// The goods id of a give, or -1 for another category.
pub(super) fn goods_of(category: i32, id: i32) -> i32 {
    if category as u32 == GOODS_CATEGORY { id } else { -1 }
}

thread_local! {
    /// The executor whose command function was entered last on this thread (the game thread runs talk scripts).
    static CURRENT_TALK_EVENT: Cell<usize> = const { Cell::new(0) };
}

/// No ESD id in a slot.
const NO_ESD: i32 = i32::MIN;
/// The grace talk ESD ids learned so far (there is one grace talk; a few slots in case).
static GRACE_ESDS: [AtomicI32; 4] = [const { AtomicI32::new(NO_ESD) }; 4];
const GRACE_ESD_LOG_MAX: u32 = 8;
static GRACE_ESD_LOGS: AtomicU32 = AtomicU32::new(0);
static TALK_EVENT_HOOKED: AtomicBool = AtomicBool::new(false);

/// A talk script asked a grace question (solo_rules' talk question hook, game thread; in a session, and outside one
/// with `no_grace_gift_copy` on): its ESD id is a grace's.
pub(crate) fn note_grace_talk_esd(esd: i32) {
    if esd < 0 || GRACE_ESDS.iter().any(|s| s.load(Ordering::Relaxed) == esd) {
        return;
    }
    for slot in &GRACE_ESDS {
        if slot.compare_exchange(NO_ESD, esd, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
            if crate::door_watch::take_line(&GRACE_ESD_LOGS, GRACE_ESD_LOG_MAX, "flag_sync: grace talk ids") {
                log::info!("flag_sync: talk ESD {esd} asks the grace questions — its gives are the grace menu's");
            }
            return;
        }
    }
}

fn is_grace_esd(esd: i32) -> bool {
    GRACE_ESDS.iter().any(|s| s.load(Ordering::Relaxed) == esd)
}

/// Whether the talk that runs the give now is a grace's: None when the executor is not known (not hooked, not
/// readable, not an executor) or no grace ESD id has been learned yet.
pub(super) fn grace_talk_now(base: usize) -> Option<bool> {
    if !TALK_EVENT_HOOKED.load(Ordering::Relaxed) || base == 0 {
        return None;
    }
    let exec = CURRENT_TALK_EVENT.try_with(Cell::get).unwrap_or(0);
    if exec < 0x10000 || !crate::door_watch::readable_always(exec, 0x20) {
        return None;
    }
    if peek::<usize>(exec) != base + TALK_EVENT_VTABLE_OFFSET {
        return None;
    }
    let esd = peek::<i32>(exec + TALK_EVENT_ESD);
    if is_grace_esd(esd) {
        Some(true)
    } else if GRACE_ESDS[0].load(Ordering::Relaxed) == NO_ESD {
        None
    } else {
        Some(false)
    }
}

/// The talk ESD id of the talk command running now (the executor whose command function was entered last on this
/// thread): None when the executor hook is not in or the executor is not readable as one (docs/plans/2026-12-08/06,
/// research 6: the stone setter and the stone flags read it).
pub(super) fn talk_esd_now(base: usize) -> Option<i32> {
    if !TALK_EVENT_HOOKED.load(Ordering::Relaxed) || base == 0 {
        return None;
    }
    let exec = CURRENT_TALK_EVENT.try_with(Cell::get).unwrap_or(0);
    // The executor entered last may be long gone: one memory check (callers ask once per stone set or Talk flag).
    if exec < 0x10000 || !crate::door_watch::readable_always(exec, 0x20) || peek::<usize>(exec) != base + TALK_EVENT_VTABLE_OFFSET {
        return None;
    }
    Some(peek::<i32>(exec + TALK_EVENT_ESD))
}

/// Hooks the executor's command function (after the direct give is hooked).
pub(super) fn install(base: usize) {
    let site = base + TALK_EVENT_RUN_OFFSET;
    if !code_reads(site, &TALK_EVENT_RUN_PROLOGUE) {
        log::warn!("flag_sync: talk command executor at {site:#x} moved; a grace give is told by its goods only");
        return;
    }
    let body = |regs: *mut Registers| {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: ilhook entry registers (read only).
            let exec = unsafe { (*regs).rcx } as usize;
            let _ = CURRENT_TALK_EVENT.try_with(|c| c.set(exec));
        }));
    };
    // SAFETY: a byte-checked function entry; the callback only stores `rcx` in a thread-local.
    let hook = unsafe { crate::hook::place_jmp_back("grace_gift: TALK_EVENT_RUN_OFFSET", site, body, CallbackOption::None, HookFlags::empty()) };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            TALK_EVENT_HOOKED.store(true, Ordering::Relaxed);
            log::info!("flag_sync: talk command executor hooked at {site:#x} (the grace menu's gives are told apart)");
        }
        Err(e) => log::warn!("flag_sync: hooking the talk command executor failed: {e:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grace_menu_give_is_not_copied() {
        // H:39391-39394: the seed's flask item, from a grace's talk.
        assert_eq!(gift_copy(RET_TALK_GIVE_DIRECT, 1, 1001, Some(true), &GRACE_GOODS), Copy::NotGrace);
        // The talk is not known: the goods guard.
        assert_eq!(gift_copy(RET_TALK_GIVE_DIRECT, 1, 1001, None, &GRACE_GOODS), Copy::NotGrace);
        assert_eq!(gift_copy(RET_TALK_GIVE_DIRECT, 1, 1075, None, &GRACE_GOODS), Copy::NotGrace);
        assert_eq!(gift_copy(RET_TALK_GIVE_DIRECT, 1, 250, Some(false), &GRACE_GOODS), Copy::NotGrace);
        // Any goods the grace's talk gives, and the seed it takes (not a hand-in either).
        assert_eq!(gift_copy(RET_TALK_GIVE_DIRECT, 1, 4321, Some(true), &GRACE_GOODS), Copy::NotGrace);
        assert_eq!(gift_copy(RET_TALK_GIVE_DIRECT, -1, 10010, Some(true), &GRACE_GOODS), Copy::NotGrace);
        assert_eq!(goods_of(0x4000_0000, 1001), 1001);
        assert_eq!(goods_of(0, 1001), -1);
    }

    #[test]
    fn an_npc_gift_is_still_copied() {
        assert_eq!(gift_copy(RET_TALK_GIVE_DIRECT, 1, 8158, Some(false), &GRACE_GOODS), Copy::Send);
        assert_eq!(gift_copy(RET_TALK_GIVE_DIRECT, 1, 8158, None, &GRACE_GOODS), Copy::Send);
        // A weapon with a flask-like id is not goods.
        assert_eq!(gift_copy(RET_TALK_GIVE_DIRECT, 1, goods_of(0, 1001), None, &GRACE_GOODS), Copy::Send);
        // Switch off (build 21): no talk known, no goods guard.
        assert_eq!(gift_copy(RET_TALK_GIVE_DIRECT, 1, -1, Some(false), &[]), Copy::Send);
        // Not a talk give.
        assert_eq!(gift_copy(RET_EMEVD_GIVE_DIRECT[0], 1, 1001, Some(true), &GRACE_GOODS), Copy::Other);
    }

    /// Review of spec 13 item 1: a seed or tear taken while the talk is not known yet (no grace question asked in this
    /// process) is the grace's, not a hand-in; with the switch off (no goods guard) it is a hand-in as in build 21.
    #[test]
    fn a_seed_taken_before_the_grace_talk_is_known_is_not_a_hand_in() {
        assert_eq!(gift_copy(RET_TALK_GIVE_DIRECT, -1, 10010, None, &GRACE_GOODS), Copy::NotGrace);
        assert_eq!(gift_copy(RET_TALK_GIVE_DIRECT, -1, 10020, Some(false), &GRACE_GOODS), Copy::NotGrace);
        assert_eq!(gift_copy(RET_TALK_GIVE_DIRECT, -1, 10010, None, &[]), Copy::HandIn, "switch off");
        // A talk that gives a seed is judged as any gift.
        assert_eq!(gift_copy(RET_TALK_GIVE_DIRECT, 1, 10010, Some(false), &GRACE_GOODS), Copy::Send);
        // Another category with the same id is not goods.
        assert_eq!(gift_copy(RET_TALK_GIVE_DIRECT, -1, goods_of(0, 10010), None, &GRACE_GOODS), Copy::HandIn);
    }

    #[test]
    fn a_hand_in_is_never_copied() {
        for qty in [0, -1, -5] {
            let c = gift_copy(RET_TALK_GIVE_DIRECT, qty, 8158, Some(false), &GRACE_GOODS);
            assert_eq!(c, Copy::HandIn);
            assert_ne!(c, Copy::Send);
            assert_ne!(gift_copy(RET_TALK_GIVE_DIRECT, qty, 8158, None, &[]), Copy::Send);
        }
    }
}
