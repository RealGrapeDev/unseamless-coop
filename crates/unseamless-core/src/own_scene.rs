//! A guest's rest plays its own scene (docs/plans/2026-12-28/07-a-guests-rest-plays-its-own-scene.md, PORT item 192, live
//! switches `guest_rest_story` and `scene_net_drain`): the pure decisions behind boss_intro.rs, cutscene_watch.rs,
//! solo_rules.rs and scene_drain.rs.
//!
//! Static analysis of 2.7.2.0 and of its event scripts (ids, instruction indexes and numbers only). Two events play a scene
//! off a player's rest: 950 (Melina's first meeting, eight graces) and 3041 (after 11109657). Both ask "is this my world"
//! first and play through EMEVD 2002[3], whose handler asks a second time by the lobby word: a guest stores a wait for the
//! host's 0x68. An event that is told "this is your world" gets a scene that is its own too: its start, its skip and its end
//! are this game's, and no message is involved.

use std::time::Duration;

use crate::melina::{COMMON_EVENT, GUARD_END_INDEX, STORY_EVENT, STORY_SLOT};

/// The events whose scene belongs to the player who rests.
pub const OWN_SCENE_EVENTS: [u32; 2] = [STORY_EVENT, 3041];
/// Counts the graces found, for six of 950's eight graces (flags 955 to 957): eight inits of common event 0.
pub const COUNTER_EVENT: u32 = 960;
/// The counter's flags, the lowest bit first.
pub const COUNTER_FLAGS: [u32; 3] = [955, 956, 957];
/// 3041's "seen" flag (950's own, 951 and 953, are main-story flags, which never leave a guest anyway).
pub const SEEN_FLAG: u32 = 3002;
/// A 0x68 for the scene this player has just seen for itself is dropped this long after it ended.
pub const SECOND_SCENE_KEEP: Duration = Duration::from_secs(60);
/// The scene flags (CSRemoIns +0xBC): it waits for the end word of the host's scene; that word came.
pub const FINISH_WAITS: u32 = 0x10;
pub const END_WORD: u32 = 0x40;

/// Whether `event`'s scene is the resting player's own.
pub fn own_scene_event(event: u32) -> bool {
    OWN_SCENE_EVENTS.contains(&event)
}

/// Whether a 2000[0] of common event 0 behind its own-world guard still runs on a guest's load: 950 and its counters.
pub fn keeps_init(slot: u32, event: u32) -> bool {
    (slot == STORY_SLOT && event == STORY_EVENT) || event == COUNTER_EVENT
}

/// Whether the 2000[0] (slot word, started event) that an event instance runs now at instruction `index` is skipped: only
/// in a load where common event 0's guard was answered "own world" (`armed`), only that instance (event 0, block -1), only
/// an init behind the guard (`index` > [`GUARD_END_INDEX`]; unread: never) and none that [`keeps_init`] names.
pub fn init_skip(event: u32, block: u32, index: Option<usize>, slot: u32, init_event: u32, armed: bool) -> bool {
    armed
        && event == COMMON_EVENT
        && block == u32::MAX
        && index.is_some_and(|i| i > GUARD_END_INDEX)
        && !keeps_init(slot, init_event)
}

/// This guest's own scene, as the drop rule sees it: its cutscene id and how long ago it ended (None: it plays).
pub type OwnRun = (i32, Option<Duration>);

/// Whether the host's 0x68 (`event`, `cutscene`) is dropped here: this player's own scene with that id plays or has just
/// ended. Any other is left alone, so a guest still watches the host's meeting.
pub fn drop_second(own: Option<OwnRun>, event: u32, cutscene: i32) -> bool {
    own_scene_event(event) && own.is_some_and(|(id, over)| id == cutscene && over.is_none_or(|d| d < SECOND_SCENE_KEEP))
}

/// What an own-scene event's scene instruction does now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnStart {
    /// Play it here.
    Play,
    /// The host's 0x68 plays the same scene here already: it becomes this player's own, and the step waits for its end.
    TakeOver,
    /// It plays: the step waits.
    Wait,
    /// This player has just seen it: the step is done.
    Done,
}

/// The other order of [`drop_second`]: the scene began before this player's own event got to it. The game's play function
/// has no test for a scene that already runs, it queues the same one again. `own`: this player's own scene; `shown`: the
/// scene this game shows or showed last, whoever started it.
pub fn own_start(own: Option<OwnRun>, shown: Option<OwnRun>, cutscene: i32) -> OwnStart {
    let [own, shown] = [own, shown].map(|run| run.filter(|(id, _)| *id == cutscene).map(|(_, over)| over));
    if own == Some(None) {
        OwnStart::Wait
    } else if shown == Some(None) {
        OwnStart::TakeOver
    } else if [own, shown].iter().any(|run| run.flatten().is_some_and(|d| d < SECOND_SCENE_KEEP)) {
        OwnStart::Done
    } else {
        OwnStart::Play
    }
}

/// Whether a scene waits for the end of the host's.
pub fn waits_for_end(flags: u32) -> bool {
    flags & FINISH_WAITS != 0 && flags & END_WORD == 0
}

/// The counter's value from its flags ([`COUNTER_FLAGS`]' order); None when one could not be read.
pub fn counter(flags: [Option<bool>; 3]) -> Option<u8> {
    flags.iter().enumerate().try_fold(0, |v, (k, on)| Some(v | (u8::from((*on)?) << k)))
}

/// The flags to write into the guest's own save when its counter there is behind the one it counted in the host's world: a
/// grace it lit there reads as found at home, where its counter then never counts it again.
pub fn counter_home(here: Option<u8>, home: Option<u8>) -> Vec<(u32, bool)> {
    match (here, home) {
        (Some(here), Some(home)) if here > home => COUNTER_FLAGS.iter().enumerate().map(|(k, id)| (*id, here >> k & 1 != 0)).collect(),
        _ => Vec::new(),
    }
}

// ---- the messages of a session while a guest's scene plays ----------------------------------------------------------------

/// The state messages (a player's 0x01, the enemies' 0x04): unreliable, the next one replaces them. Read and dropped.
pub const STATE_KINDS: [u8; 2] = [0x01, 0x04];
/// "This character got that effect" (0x24 a character by handle, 0x26 the sender's own player): reliable, sent again every
/// frame by a lasting effect (a host at a grace: 200 a second). Read, and the last of each kept for the game.
pub const EFFECT_KINDS: [u8; 2] = [0x24, 0x26];
/// Messages read of one kind in one frame.
pub const DRAIN_PER_FRAME: u32 = 64;
/// The game itself asked for the state messages this recently: it still reads them, nothing is taken from it.
pub const GAME_READS: Duration = Duration::from_millis(250);
/// Kept effect messages (different ones); with more, the rest wait in the pool.
pub const KEPT_MAX: usize = 512;

/// Whether this game empties the queues itself this frame: a guest in the running session, a scene plays, and the game has
/// stopped reading.
pub fn drains(switch: bool, guest_in_world: bool, playing: bool, game_asked: Option<Duration>) -> bool {
    switch && guest_in_world && playing && game_asked.is_none_or(|d| d >= GAME_READS)
}

/// One effect message as it came.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Effect {
    /// Its sender (Steam id).
    pub from: u64,
    pub kind: u8,
    data: [u8; 16],
    len: u8,
}

impl Effect {
    /// None: not one of [`EFFECT_KINDS`], or another length than the game's.
    pub fn new(from: u64, kind: u8, bytes: &[u8]) -> Option<Effect> {
        let len = match kind {
            0x24 => 16,
            0x26 => 8,
            _ => return None,
        };
        let mut data = [0; 16];
        data[..len].copy_from_slice(bytes.get(..len).filter(|_| bytes.len() == len)?);
        Some(Effect { from, kind, data, len: len as u8 })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.data[..usize::from(self.len)]
    }

    /// Who got what: everything but the time it was given (0x24: +8, 0x26: +0).
    fn same(&self, other: &Effect) -> bool {
        let what = |e: &Effect| match e.kind {
            0x24 => (e.data[..8].to_vec(), e.data[12..16].to_vec()),
            _ => (Vec::new(), e.data[4..8].to_vec()),
        };
        (self.from, self.kind) == (other.from, other.kind) && what(self) == what(other)
    }
}

/// The effect messages read while the game did not: the last of each, in the order they came.
#[derive(Default)]
pub struct Kept {
    list: Vec<Effect>,
}

impl Kept {
    pub const fn new() -> Self {
        Kept { list: Vec::new() }
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn put(&mut self, e: Effect) {
        self.list.retain(|k| !k.same(&e));
        self.list.push(e);
    }

    /// The oldest one of `kind` from `from`, if the reader's buffer holds it.
    pub fn take(&mut self, from: u64, kind: u8, room: usize) -> Option<Effect> {
        let at = self.list.iter().position(|k| (k.from, k.kind) == (from, kind))?;
        let e = self.list.remove(at);
        (e.bytes().len() <= room).then_some(e)
    }

    pub fn clear(&mut self) {
        self.list.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: fn(u64) -> Duration = Duration::from_secs;

    /// All 587 scripts: these two wait for a rest (9000) and run a scene.
    #[test]
    fn only_950_and_3041() {
        assert!(own_scene_event(950) && own_scene_event(3041));
        for other in [901, 902, 910, 960, 3040, 10_010_020, 18_000_020] {
            assert!(!own_scene_event(other), "{other}");
        }
    }

    /// Common event 0 behind its guard: 950 at 156, its counters at 157 to 164 (slots 0-4 and 6-8).
    #[test]
    fn only_950_and_its_counters_start_from_event_0_on_a_client() {
        assert!(keeps_init(0, 950) && !keeps_init(1, 950));
        for (k, slot) in [0, 1, 2, 3, 4, 6, 7, 8].into_iter().enumerate() {
            assert!(!init_skip(COMMON_EVENT, u32::MAX, Some(157 + k), slot, COUNTER_EVENT, true), "slot {slot}");
        }
        for (at, slot, event) in [(62, 0, 945), (63, 0, 920), (117, 0, 1800), (165, 0, 780), (182, 0, 1100)] {
            assert!(init_skip(COMMON_EVENT, u32::MAX, Some(at), slot, event, true), "{event}");
        }
        assert!(!init_skip(COMMON_EVENT, u32::MAX, Some(156), 0, 950, true));
        assert!(!init_skip(COMMON_EVENT, u32::MAX, Some(165), 0, 780, false), "the guard not answered in this load");
        assert!(!init_skip(1, u32::MAX, Some(165), 0, 780, true), "another event");
        assert!(!init_skip(COMMON_EVENT, 0x0A00_0000, Some(165), 0, 780, true), "a map block's event 0");
    }

    /// The inits before the guard (900, 910, 1400-1403, 1600), which run on every client, are never skipped, nor the guard's
    /// own instructions, nor an init whose position could not be read.
    #[test]
    fn a_pre_guard_init_is_never_skipped() {
        for index in 0..=GUARD_END_INDEX {
            assert!(!init_skip(COMMON_EVENT, u32::MAX, Some(index), 0, 900, true), "index {index}");
        }
        assert!(!init_skip(COMMON_EVENT, u32::MAX, None, 0, 970, true));
    }

    #[test]
    fn a_second_0x68_is_dropped_only_for_the_same_scene() {
        let playing = Some((60_420_005, None));
        assert!(drop_second(playing, 950, 60_420_005));
        assert!(!drop_second(playing, 950, 60_420_001), "the host met her at another grace");
        assert!(!drop_second(Some((10_010_000, None)), 10_010_020, 10_010_000), "a boss's scene");
        assert!(drop_second(Some((60_420_005, Some(S(59)))), 950, 60_420_005));
        assert!(!drop_second(Some((60_420_005, Some(S(60)))), 950, 60_420_005));
        assert!(!drop_second(None, 950, 60_420_005));
    }

    /// Both rest at the same grace, the host first: its 0x68 plays here before this player's own 950 gets to the scene.
    #[test]
    fn a_scene_the_host_started_first_is_not_played_twice() {
        let id = 60_420_005;
        assert_eq!(own_start(None, Some((id, None)), id), OwnStart::TakeOver);
        assert_eq!(own_start(Some((id, None)), Some((id, None)), id), OwnStart::Wait, "taken over: until it is over");
        assert_eq!(own_start(Some((id, Some(S(0)))), Some((id, Some(S(0)))), id), OwnStart::Done);
        assert_eq!(own_start(None, Some((id, Some(S(59)))), id), OwnStart::Done, "watched to its end before this rest");
        assert_eq!(own_start(None, Some((id, Some(S(60)))), id), OwnStart::Play);
        // Nothing shown, or another scene: this player's own.
        assert_eq!(own_start(None, None, id), OwnStart::Play);
        assert_eq!(own_start(None, Some((60_420_001, None)), id), OwnStart::Play, "the host met her at another grace");
        assert_eq!(own_start(Some((60_420_001, None)), None, id), OwnStart::Play);
    }

    #[test]
    fn an_end_wait_is_a_scene_without_the_end_word() {
        assert!(waits_for_end(0x10) && waits_for_end(0x34));
        assert!(!waits_for_end(0x50) && !waits_for_end(0x04));
    }

    #[test]
    fn the_counter_goes_home_only_upwards() {
        let bits = |v: u8| [0, 1, 2].map(|k| Some(v >> k & 1 != 0));
        assert_eq!(counter(bits(3)), Some(3));
        assert_eq!(counter(bits(4)), Some(4));
        assert_eq!(counter([Some(true), None, Some(false)]), None);
        assert_eq!(counter_home(Some(2), Some(1)), [(955, false), (956, true), (957, false)]);
        assert!(counter_home(Some(2), Some(2)).is_empty());
        assert!(counter_home(Some(1), Some(3)).is_empty());
        assert!(counter_home(None, Some(3)).is_empty() && counter_home(Some(3), None).is_empty());
    }

    #[test]
    fn state_messages_drain_only_on_a_client_in_a_scene() {
        assert!(drains(true, true, true, None));
        assert!(drains(true, true, true, Some(GAME_READS)));
        assert!(!drains(true, true, true, Some(Duration::from_millis(16))), "the game reads them itself");
        assert!(!drains(true, true, false, None), "no scene");
        assert!(!drains(true, false, true, None), "the host, or a session that is not running");
        assert!(!drains(false, true, true, None));
    }

    fn effect26(from: u64, time: u32, id: u32) -> Effect {
        Effect::new(from, 0x26, &[time.to_le_bytes(), id.to_le_bytes()].concat()).unwrap()
    }

    fn effect24(from: u64, handle: u64, time: u32, id: u32) -> Effect {
        Effect::new(from, 0x24, &[&handle.to_le_bytes()[..], &time.to_le_bytes(), &id.to_le_bytes()].concat()).unwrap()
    }

    /// 200 messages a second of a lasting effect are one message for the game; the last one, with its time.
    #[test]
    fn the_last_of_each_effect_is_kept_in_order() {
        let mut kept = Kept::new();
        for t in 0..5000 {
            kept.put(effect26(7, t, 4289));
            kept.put(effect26(7, t, 20_000));
            kept.put(effect24(7, 0xA, t, 4289));
        }
        kept.put(effect24(7, 0xB, 1, 4289));
        kept.put(effect26(9, 1, 4289));
        assert_eq!(kept.len(), 5);
        assert_eq!(kept.take(7, 0x26, 8), Some(effect26(7, 4999, 4289)));
        assert_eq!(kept.take(7, 0x26, 8), Some(effect26(7, 4999, 20_000)));
        assert_eq!(kept.take(7, 0x26, 8), None, "the other one is player 9's");
        assert_eq!(kept.take(7, 0x24, 16), Some(effect24(7, 0xA, 4999, 4289)));
        assert_eq!(kept.take(7, 0x24, 8), None, "a buffer it does not fit in: gone");
        assert_eq!(kept.take(9, 0x26, 8), Some(effect26(9, 1, 4289)));
        assert!(kept.is_empty());
    }

    #[test]
    fn only_whole_effect_messages_are_kept() {
        assert!(Effect::new(7, 0x26, &[0; 16]).is_none());
        assert!(Effect::new(7, 0x24, &[0; 8]).is_none());
        assert!(Effect::new(7, 0x0e, &[0; 16]).is_none());
    }
}
