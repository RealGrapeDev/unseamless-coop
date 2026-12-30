//! Hidden walls, seals and gesture spots work for whoever hits or gestures
//! (docs/plans/2026-12-28/15-a-hit-or-gesture-counts-for-whoever-makes-it.md, PORT item 198; the pure decisions are
//! `unseamless_core::hand_wait`). Owner: "the guest can do by hand everything the host can".
//!
//! From solo_rules' two "is this my world" hooks (game thread, inside a script's own test), after every older answer:
//! - on a guest, the world test of a script that waits for this player's own hit, gesture or spell answers "my world"
//!   ([`condition`], [`now`]). The guest's copy of the script then goes on, and the game's own message 0x31 carries the host's copy
//!   over the same step;
//! - on a guest, "in my own world, do not make this beast invincible" answers "my world" (the rise puzzles): a hit on an
//!   invincible body is never recorded;
//! - on the host, the last boss's "this player is lost" (20012821, his second grab) answers "another world" while another player
//!   stands: its script makes him untouchable until the world starts over, and the other player's fight could not be won.
//!
//! Static analysis of 2.7.2.0 (read-only). A condition (3[26]) is asked once when its instruction runs (`0x140584B20`) and then
//! every frame while the event waits. The index of its instruction is stored in it right after the first ask (+0x1C, from the
//! event's `[+0xC0]` through its vtable's slot 10, `0x140583E20`); at the first ask itself the event still stands on that
//! instruction. While it waits, the event already points at the instruction after the wait.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use unseamless_core::boss_start::Recognised;
use unseamless_core::hand_wait::{self as rule, Hand, Own, Script};

/// The condition's set-up: `call [rax+50h]; mov [rdi+1Ch], eax`.
const CONDITION_INDEX_STORE_OFFSET: usize = 0x1_4058_4b90 - 0x1_4000_0000;
const CONDITION_INDEX_STORE_PROLOGUE: [u8; 6] = [0xFF, 0x50, 0x50, 0x89, 0x47, 0x1C];
/// What that call answers: `mov eax, [rcx+0C0h]; ret`.
const EVENT_INDEX_OFFSET: usize = 0x1_4058_3e20 - 0x1_4000_0000;
const EVENT_INDEX_PROLOGUE: [u8; 7] = [0x8B, 0x81, 0xC0, 0x00, 0x00, 0x00, 0xC3];
const CONDITION_INDEX: usize = 0x1c;

/// The index a condition stores can be trusted (the bytes above).
static INDEX_OK: AtomicBool = AtomicBool::new(false);
static SCRIPTS: Mutex<Option<Recognised<Script>>> = Mutex::new(None);
/// The events whose line was written (one per event id).
static SAID: Mutex<Vec<u32>> = Mutex::new(Vec::new());
const SAID_MAX: usize = 1024;
static LINES: AtomicU32 = AtomicU32::new(0);
const LINES_MAX: u32 = 300;

fn peek<T: Copy + Default>(addr: usize) -> T {
    crate::patch::field::<T>(addr, 0)
}

/// Check the code this rests on (no hook).
pub fn install(base: usize) {
    let ok = crate::door_watch::code_matches(base + CONDITION_INDEX_STORE_OFFSET, &CONDITION_INDEX_STORE_PROLOGUE)
        && crate::door_watch::code_matches(base + EVENT_INDEX_OFFSET, &EVENT_INDEX_PROLOGUE);
    INDEX_OK.store(ok, Ordering::Relaxed);
    if !ok {
        log::warn!("hand_waits: a condition's index is not where it was; hidden walls, seals and gestures count for the host only");
    }
}

fn say(id: u32, text: impl FnOnce() -> String) {
    let first = SAID.try_lock().is_ok_and(|mut said| {
        let new = !said.contains(&id) && said.len() < SAID_MAX;
        if new {
            said.push(id);
        }
        new
    });
    if first && crate::door_watch::take_line(&LINES, LINES_MAX, "hand_waits: lines") {
        log::info!("hand_waits: {}", text());
    }
}

/// What event `id` (running at `event`) is, read once.
fn script(id: u32, event: usize) -> Script {
    let load = crate::world_load::seq();
    if let Some(known) = SCRIPTS.lock().ok().and_then(|mut kept| kept.get_or_insert_with(Recognised::default).get(id, load)) {
        return known;
    }
    let read = crate::solo_feel::filled_script(event).map(|list| rule::read(&list));
    if let Ok(mut kept) = SCRIPTS.lock() {
        kept.get_or_insert_with(Recognised::default).put(id, load, read, Script::default());
    }
    read.unwrap_or_default()
}

/// Whether a condition belongs to one of `own` (pure). `stored`: the index in the condition; `at`: the instruction the event
/// stands on. 0 is stored until the first ask is over.
fn is_own(own: Own, stored: u32, at: Option<usize>) -> bool {
    match stored as usize {
        0 => own.has(0) || at.is_some_and(|at| own.has(at)),
        k => own.has(k),
    }
}

/// How the world test `cond` (3[26], asking for "my world") of event `id` reads here: true "my world", false "another world".
/// None: the game's own answer.
pub(crate) fn condition(id: u32, event: usize, cond: usize) -> Option<bool> {
    if !crate::solo_rules::live_guest_hand_waits() || !INDEX_OK.load(Ordering::Relaxed) || !crate::solo_rules::in_session() {
        return None;
    }
    let guest = crate::solo_feel::is_guest();
    let (own, kind) = match (script(id, event).hand, guest) {
        (Hand::Deed { kind, own }, true) => (own, Some(kind)),
        (Hand::Loss { own }, false) => (own, None),
        _ => return None,
    };
    if !is_own(own, peek::<u32>(cond + CONDITION_INDEX), crate::door_watch::current_index(event)) {
        return None;
    }
    if let Some(kind) = kind {
        say(id, || format!("hand wait: event {id} ({}) - this guest's own counts", kind.text()));
        return Some(true);
    }
    let stands = crate::party_view::is_host() == Some(true)
        && crate::boss_start::copy_list().iter().any(|c| c.2 && crate::party_view::stands_here(c.0));
    if stands {
        say(id, || format!("event {id}: another player stands - this player's loss does not take the boss out of the fight"));
    }
    stands.then_some(false)
}

/// Whether the immediate world test `event` stands on (1003[12-14]) answers "my world" on this guest.
pub(crate) fn now(id: u32, event: usize) -> bool {
    if !crate::solo_rules::live_guest_hand_waits() || !crate::solo_feel::is_guest() {
        return false;
    }
    let script = script(id, event);
    let Some(at) = crate::door_watch::current_index(event) else { return false };
    if script.beasts.has(at) {
        say(id, || format!("event {id}: its beast can be hit by this guest too"));
        return true;
    }
    let Hand::Deed { own, .. } = script.hand else { return false };
    if !own.has(at) {
        return false;
    }
    // What the test keeps from being set reads so already: the deed is done.
    let done = crate::solo_feel::filled_script(event)
        .and_then(|list| rule::sets(&list, at))
        .is_some_and(|(flag, on)| crate::flag_sync::read_flag(flag) == Some(on));
    !done
}

/// Whether `event`, whose script only draws, is the first of its id to read "I am the host" on this guest (solo_rules'
/// multiplay state test, live switch `guest_world_drawing`).
pub(crate) fn host_only_drawing(id: u32) {
    say(id, || format!("event {id} only draws and asks for the host - answered yes, nothing is drawn against this guest"));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 90005410: its own tests are 6, 10 and 15; its other condition is 1.
    #[test]
    fn a_condition_is_named_by_its_own_instruction() {
        let own = |list: &[usize]| {
            // The pure reader fills `Own`: a wall's script, with the world test moved to each index.
            let (lead, rest) = (list[0], [(3, 26, vec![1]), (3, 23, vec![1, 14_001_612, 20000]), (0, 0, vec![65792])]);
            let mut script = vec![(2005, 3, Vec::new()); lead];
            script.extend(rest);
            match rule::read(&script).hand {
                Hand::Deed { own, .. } => own,
                other => panic!("{other:?}"),
            }
        };
        let ten = own(&[10]);
        // Polled while the event waits at 14 (it points at 15 then): the stored index counts, not the event's.
        assert!(is_own(ten, 10, Some(15)) && is_own(ten, 10, None));
        assert!(!is_own(ten, 1, Some(5)) && !is_own(ten, 1, Some(10)));
        // The first ask: nothing is stored yet, the event stands on the instruction.
        assert!(is_own(ten, 0, Some(10)) && !is_own(ten, 0, Some(1)) && !is_own(ten, 0, None));
        // A test that is the script's first instruction (20012821).
        let first = own(&[0]);
        assert!(is_own(first, 0, Some(0)) && is_own(first, 0, Some(3)) && !is_own(first, 7, Some(0)));
    }
}
