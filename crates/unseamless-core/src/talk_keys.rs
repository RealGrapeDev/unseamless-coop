//! NPC talk heard on both games: the pure decisions of talk_sync's keys (docs/plans/2026-12-09/09-talk-heard-on-both-
//! games.md, PORT item 166; live switches `talk_key_owner` and `talk_on_mirror`).
//!
//! Build 25 (the Roundtable): two talk scripts shared one key (talk ESD id, map block). The one whose instance played a
//! line reported it, the other one, idle in the same frame, reported its END: the listener got each line with its END
//! in one frame and heard nothing. Here:
//! - a talk script's key carries its owner (the entity id of the character its instance's +0x40 handle names; a script
//!   with no such character gets its order among the scripts of its (ESD, block) in this load), so two NPCs sharing a
//!   talk ESD and a block are two keys ([`Registry`], [`owner_tag`], [`owner_word`]);
//! - a key plays while any of its scripts is active, and its END goes only once no script of it was active for
//!   [`END_IDLE_FRAMES`] frames running ([`key_playing`], [`end_due`]);
//! - Melina's lines (talk ESD 3000) start only on her mirror's own talk script, held while her mirror is coming, at
//!   most [`MIRROR_WAIT`] ([`melina_start`]);
//! - talk_watch's identical repeats are counted, not logged one by one ([`Fold`]).
//!
//! Spec 2026-12-09b/10 (PORT item 179): a script not updated for [`STALE_FRAMES`] frames leaves its key
//! ([`Registry::prune`]); a key's END is held only for another script still in the registry ([`Registry::others_live`]);
//! the live scripts per owner are counted for the same-owner probe ([`Registry::live_by_owner`]).

use std::time::Duration;

/// An owner tag made from a script's order (no character found): this bit is set (entity ids stay below it).
pub const ORDER_TAG: u32 = 0x8000_0000;
/// A key's END waits until no script of it was active for this many frames running.
pub const END_IDLE_FRAMES: u32 = 2;
/// A Melina line waits at most this long for her mirror; then it plays as build 25 did (any ESD 3000 script).
pub const MIRROR_WAIT: Duration = Duration::from_secs(5);
/// (ESD, block)s followed per load, and scripts per (ESD, block), at most.
pub const REGISTRY_KEYS_MAX: usize = 64;
pub const REGISTRY_SCRIPTS_MAX: usize = 8;

/// A script's owner tag (pure): the entity id of its character, or [`ORDER_TAG`] | its order when it has none (entity
/// 0, or an id with the tag bit set, which no map entity has).
pub fn owner_tag(entity: u32, order: usize) -> u32 {
    if entity != 0 && entity & ORDER_TAG == 0 { entity } else { ORDER_TAG | (order as u32 & 0xff) }
}

/// The owner as it goes on the wire (pure): `e<entity>`, `o<order>`, or nothing for no owner (0: build 25 keys).
pub fn owner_word(tag: u32) -> String {
    match tag {
        0 => String::new(),
        t if t & ORDER_TAG != 0 => format!("o{}", t & !ORDER_TAG),
        t => format!("e{t}"),
    }
}

/// [`owner_word`] read back (pure); anything else (a build 25 peer sends none) is 0.
pub fn parse_owner_word(word: &str) -> u32 {
    let (kind, rest) = word.split_at(word.len().min(1));
    match (kind, rest.parse::<u32>()) {
        ("e", Ok(e)) if e != 0 && e & ORDER_TAG == 0 => e,
        ("o", Ok(o)) if o <= 0xff => ORDER_TAG | o,
        _ => 0,
    }
}

/// Whether a key plays (pure): any of its scripts is active (this update's, and those seen earlier in the frame).
pub fn key_playing(scripts: &[bool]) -> bool {
    scripts.iter().any(|a| *a)
}

/// Whether a key's END may go (pure): no script of it was active for [`END_IDLE_FRAMES`] frames running.
pub fn end_due(frames_idle: u32) -> bool {
    frames_idle >= END_IDLE_FRAMES
}

/// Where a received Melina line (talk ESD 3000) may start (pure).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MelinaStart {
    /// This script is her mirror's own talk script: start it here.
    Start,
    /// Not here: her mirror stands on another script, or is coming (the sender's SHOW pending or armed here).
    Hold,
    /// No mirror to wait for, or waited [`MIRROR_WAIT`]: build 25 (the first ESD 3000 script that updates).
    Fallback,
}

/// The start choice for a Melina line on the talk instance `ti` (pure): `her` her mirror's own talk instance once seen,
/// `coming` a SHOW pending or a mirror armed or created whose talk script was not seen yet, `waited` since the line's
/// talk was first reported.
pub fn melina_start(her: Option<usize>, coming: bool, ti: usize, waited: Duration) -> MelinaStart {
    match her {
        Some(h) if h == ti => MelinaStart::Start,
        Some(_) => MelinaStart::Hold,
        None if coming && waited < MIRROR_WAIT => MelinaStart::Hold,
        None => MelinaStart::Fallback,
    }
}

/// docs/plans/2026-12-09b/10 decision 1 (PORT item 179, under `talk_key_owner`): a script not updated for this many
/// frames leaves its key ([`Registry::prune`]).
pub const STALE_FRAMES: u32 = 120;
/// Decision 2's probe: a script updated within this many frames counts as live ([`Registry::live_by_owner`]).
pub const LIVE_FRAMES: u32 = 30;

/// One talk script of an (ESD, block) in this load: its address, its owner handle and the entity found for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Script {
    pub script: usize,
    pub handle: u64,
    pub entity: u32,
    /// The handle named a character (whatever its entity id).
    pub chr: bool,
    /// Spec 2026-12-09b/10: the frame of its last update.
    pub seen_frame: u32,
}

/// What [`Registry::note`] answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Noted {
    /// The script's owner tag.
    pub tag: u32,
    /// A new script joined an (ESD, block) that now has two or more: every script's owner tag, in order.
    pub shared: Option<Vec<u32>>,
}

/// A script in its key's list with the order it got when it was noted (kept when an earlier one is pruned).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    s: Script,
    order: usize,
}

impl Entry {
    fn tag(&self) -> u32 {
        owner_tag(self.s.entity, self.order)
    }
}

/// One (ESD, block)'s scripts and the order the next new one gets.
#[derive(Clone, Debug)]
struct KeyList {
    key: (i32, u32),
    list: Vec<Entry>,
    next: usize,
}

/// The talk scripts seen per (ESD, block) in a load, in the order they first updated (pure). Spec 2026-12-09b/10: a
/// script that stops updating leaves after [`STALE_FRAMES`]; one that returns later is noted again with a new order.
#[derive(Clone, Debug, Default)]
pub struct Registry {
    load: u32,
    keys: Vec<KeyList>,
}

impl Registry {
    pub const fn new() -> Registry {
        Registry { load: 0, keys: Vec::new() }
    }

    fn list(&self, load: u32, key: (i32, u32)) -> Option<&[Entry]> {
        if load != self.load {
            return None;
        }
        self.keys.iter().find(|k| k.key == key).map(|k| k.list.as_slice())
    }

    /// The entity cached for `script` with this owner `handle` in `load`, if it was looked up.
    pub fn cached(&self, load: u32, key: (i32, u32), script: usize, handle: u64) -> Option<(u32, bool)> {
        self.list(load, key)?.iter().find(|e| e.s.script == script && e.s.handle == handle).map(|e| (e.s.entity, e.s.chr))
    }

    /// Spec 2026-12-09b/10 decision 1: drop every script of `load` not updated for [`STALE_FRAMES`] frames by `frame`
    /// (the rest keep their order); answers the dropped ones: (key, script, frames since its last update).
    pub fn prune(&mut self, load: u32, frame: u32) -> Vec<((i32, u32), usize, u32)> {
        let mut dropped = Vec::new();
        if load != self.load {
            return dropped;
        }
        for k in &mut self.keys {
            let key = k.key;
            k.list.retain(|e| {
                let idle = frame.wrapping_sub(e.s.seen_frame);
                if idle >= STALE_FRAMES {
                    dropped.push((key, e.s.script, idle));
                }
                idle < STALE_FRAMES
            });
        }
        self.keys.retain(|k| !k.list.is_empty());
        dropped
    }

    /// Note `script`'s owner (`entity` 0: no character, or not looked up), and answer its tag. A load starts a new list.
    pub fn note(&mut self, load: u32, key: (i32, u32), s: Script) -> Noted {
        if load != self.load {
            self.load = load;
            self.keys.clear();
        }
        let i = match self.keys.iter().position(|k| k.key == key) {
            Some(i) => i,
            None => {
                if self.keys.len() >= REGISTRY_KEYS_MAX {
                    self.keys.remove(0);
                }
                self.keys.push(KeyList { key, list: Vec::new(), next: 0 });
                self.keys.len() - 1
            }
        };
        let k = &mut self.keys[i];
        let mut joined = false;
        let order = match k.list.iter().position(|e| e.s.script == s.script) {
            Some(p) => {
                k.list[p].s = s;
                k.list[p].order
            }
            None if k.list.len() < REGISTRY_SCRIPTS_MAX => {
                let order = k.next;
                k.next += 1;
                k.list.push(Entry { s, order });
                joined = k.list.len() >= 2;
                order
            }
            None => REGISTRY_SCRIPTS_MAX,
        };
        let shared = joined.then(|| k.list.iter().map(Entry::tag).collect());
        Noted { tag: owner_tag(s.entity, order), shared }
    }

    /// Whether some script of `key` in `load` has the owner `tag` (a received line's owner is known here).
    pub fn has_owner(&self, load: u32, key: (i32, u32), tag: u32) -> bool {
        self.list(load, key).is_some_and(|list| list.iter().any(|e| e.tag() == tag))
    }

    /// The first script of `key` seen in `load` (of those still in the registry).
    pub fn first(&self, load: u32, key: (i32, u32)) -> Option<usize> {
        self.list(load, key)?.first().map(|e| e.s.script)
    }

    /// How many scripts `key` holds in `load`.
    pub fn scripts(&self, load: u32, key: (i32, u32)) -> usize {
        self.list(load, key).map_or(0, <[Entry]>::len)
    }

    /// Spec 2026-12-09b/10 decision 2: per owner tag (in the scripts' order), how many scripts of `key` were updated
    /// within `window` frames of `frame`.
    pub fn live_by_owner(&self, load: u32, key: (i32, u32), frame: u32, window: u32) -> Vec<(u32, usize)> {
        let mut out: Vec<(u32, usize)> = Vec::new();
        for e in self.list(load, key).unwrap_or_default() {
            if frame.wrapping_sub(e.s.seen_frame) > window {
                continue;
            }
            match out.iter_mut().find(|(t, _)| *t == e.tag()) {
                Some((_, n)) => *n += 1,
                None => out.push((e.tag(), 1)),
            }
        }
        out
    }

    /// Spec 2026-12-09b/10 decision 1 (the END): whether another script than `script` of `key` with the owner `tag` (0:
    /// any owner, the key's tag with no owner) is still in the registry at `frame` (updated within [`STALE_FRAMES`]).
    pub fn others_live(&self, load: u32, key: (i32, u32), tag: u32, script: usize, frame: u32) -> bool {
        self.list(load, key).is_some_and(|list| {
            list.iter().any(|e| {
                e.s.script != script && frame.wrapping_sub(e.s.seen_frame) < STALE_FRAMES && (tag == 0 || e.tag() == tag)
            })
        })
    }
}

/// talk_watch's repeat folding (pure): a line identical to one of the last two written is counted instead of written;
/// a count is said when its line leaves the last two.
#[derive(Clone, Debug, Default)]
pub struct Fold {
    recent: Vec<(String, i32, i32, u32)>,
}

impl Fold {
    pub const fn new() -> Fold {
        Fold { recent: Vec::new() }
    }

    /// Whether `text` (talk `base`, line `line`) is written, and the counts said now: (base, line, repeats).
    pub fn admit(&mut self, text: &str, base: i32, line: i32) -> (bool, Vec<(i32, i32, u32)>) {
        if let Some(e) = self.recent.iter_mut().find(|e| e.0 == text) {
            e.3 += 1;
            return (false, Vec::new());
        }
        let mut said = Vec::new();
        if self.recent.len() >= 2 {
            let e = self.recent.remove(0);
            if e.3 > 0 {
                said.push((e.1, e.2, e.3));
            }
        }
        self.recent.push((text.to_string(), base, line, 0));
        (true, said)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_plays_while_any_script_is_active() {
        assert!(key_playing(&[false, true]));
        assert!(key_playing(&[true]));
        assert!(!key_playing(&[false, false]));
        assert!(!key_playing(&[]));
    }

    #[test]
    fn end_waits_two_idle_frames() {
        // The Roundtable: script A plays, script B (same key) is idle in the same frame: no END.
        assert!(!end_due(0));
        assert!(!end_due(1));
        assert!(end_due(2));
        assert!(end_due(30));
    }

    #[test]
    fn a_melina_line_waits_for_the_mirror() {
        let s = Duration::from_secs(1);
        // Her mirror's own script starts it; any other script holds.
        assert_eq!(melina_start(Some(0x5000), false, 0x5000, s), MelinaStart::Start);
        assert_eq!(melina_start(Some(0x5000), false, 0x6000, Duration::from_secs(60)), MelinaStart::Hold);
        // Her mirror is coming: held up to 5 s, then build 25.
        assert_eq!(melina_start(None, true, 0x6000, s), MelinaStart::Hold);
        assert_eq!(melina_start(None, true, 0x6000, MIRROR_WAIT), MelinaStart::Fallback);
        // No mirror to wait for: build 25 at once.
        assert_eq!(melina_start(None, false, 0x6000, s), MelinaStart::Fallback);
    }

    #[test]
    fn owners_go_on_the_wire_and_back() {
        assert_eq!(owner_tag(11_000_100, 0), 11_000_100);
        assert_eq!(owner_tag(0, 1), ORDER_TAG | 1);
        for tag in [0, 11_000_100, ORDER_TAG | 2] {
            assert_eq!(parse_owner_word(&owner_word(tag)), tag);
        }
        assert_eq!(owner_word(0), "");
        assert_eq!(parse_owner_word(""), 0);
        assert_eq!(parse_owner_word("x7"), 0);
        assert_eq!(parse_owner_word("e"), 0);
    }

    #[test]
    fn two_scripts_of_one_key_are_two_owners() {
        let mut r = Registry::default();
        let key = (314_001_110, 0x0b0a_0000);
        let a = r.note(5, key, Script { script: 0xa0, handle: 1, entity: 11_100_700, chr: true, seen_frame: 0 });
        assert_eq!(a, Noted { tag: 11_100_700, shared: None });
        let b = r.note(5, key, Script { script: 0xb0, handle: 2, entity: 0, chr: false, seen_frame: 0 });
        assert_eq!(b, Noted { tag: ORDER_TAG | 1, shared: Some(vec![11_100_700, ORDER_TAG | 1]) });
        // Seen again: no new shared line, the cache answers.
        assert_eq!(r.note(5, key, Script { script: 0xb0, handle: 2, entity: 0, chr: false, seen_frame: 0 }).shared, None);
        assert_eq!(r.cached(5, key, 0xa0, 1), Some((11_100_700, true)));
        assert_eq!(r.cached(5, key, 0xa0, 9), None, "another handle is looked up again");
        assert!(r.has_owner(5, key, 11_100_700));
        assert!(!r.has_owner(5, key, 11_100_701));
        assert_eq!(r.first(5, key), Some(0xa0));
        // A load starts over.
        assert_eq!(r.cached(6, key, 0xa0, 1), None);
        assert_eq!(r.note(6, key, Script { script: 0xb0, handle: 2, entity: 0, chr: false, seen_frame: 0 }).tag, ORDER_TAG);
    }

    fn at(script: usize, entity: u32, frame: u32) -> Script {
        Script { script, handle: script as u64, entity, chr: entity != 0, seen_frame: frame }
    }

    #[test]
    fn a_stale_script_leaves_the_key() {
        let mut r = Registry::default();
        let key = (2000, 0x3c2a_2500);
        r.note(7, key, at(0xa0, 0, 0));
        r.note(7, key, at(0xb0, 0, 10));
        assert_eq!(r.prune(7, 119), vec![]);
        // 0xa0 last updated at frame 0: gone at frame 120; 0xb0 keeps its order (its tag o1).
        assert_eq!(r.prune(7, 120), vec![(key, 0xa0, 120)]);
        assert_eq!(r.scripts(7, key), 1);
        assert_eq!(r.first(7, key), Some(0xb0));
        assert!(r.has_owner(7, key, ORDER_TAG | 1));
        assert!(!r.has_owner(7, key, ORDER_TAG));
        assert_eq!(r.note(7, key, at(0xb0, 0, 121)).tag, ORDER_TAG | 1);
        // Another load's prune changes nothing; a key left empty is gone.
        assert_eq!(r.prune(8, 1000), vec![]);
        assert_eq!(r.prune(7, 300), vec![(key, 0xb0, 179)]);
        assert_eq!(r.scripts(7, key), 0);
        assert_eq!(r.first(7, key), None);
    }

    #[test]
    fn a_returning_script_is_noted_again() {
        let mut r = Registry::default();
        let key = (2000, 0x3c2a_2500);
        r.note(7, key, at(0xa0, 0, 0));
        r.note(7, key, at(0xb0, 0, 100));
        assert_eq!(r.prune(7, 130), vec![(key, 0xa0, 130)]);
        // 0xa0 updates again: a new script with a new order (o2), and the key's owners are said again.
        let back = r.note(7, key, at(0xa0, 0, 131));
        assert_eq!(back, Noted { tag: ORDER_TAG | 2, shared: Some(vec![ORDER_TAG | 1, ORDER_TAG | 2]) });
        // An entity's tag does not change.
        let mut r = Registry::default();
        r.note(7, key, at(0xa0, 1_042_370_100, 0));
        assert_eq!(r.prune(7, 200).len(), 1);
        assert_eq!(r.note(7, key, at(0xa0, 1_042_370_100, 201)).tag, 1_042_370_100);
    }

    #[test]
    fn live_by_owner_counts_only_recent_updates() {
        let mut r = Registry::default();
        let key = (2000, 0x3c2a_2500);
        let e = 1_042_370_100;
        r.note(7, key, at(0xa0, e, 0));
        r.note(7, key, at(0xb0, e, 90));
        r.note(7, key, at(0xc0, e, 100));
        r.note(7, key, at(0xd0, 0, 100));
        assert_eq!(r.scripts(7, key), 4);
        // At frame 110: 0xa0 is 110 frames old (still in the registry, not live), the others live.
        assert_eq!(r.live_by_owner(7, key, 110, LIVE_FRAMES), vec![(e, 2), (ORDER_TAG | 3, 1)]);
        assert_eq!(r.live_by_owner(7, key, 125, LIVE_FRAMES), vec![(e, 1), (ORDER_TAG | 3, 1)]);
        assert_eq!(r.live_by_owner(8, key, 110, LIVE_FRAMES), vec![]);
    }

    #[test]
    fn end_ignores_pruned_scripts() {
        let mut r = Registry::default();
        let key = (2000, 0x3c2a_2500);
        let e = 1_042_370_100;
        r.note(7, key, at(0xa0, e, 0));
        r.note(7, key, at(0xb0, e, 50));
        // 0xb0 goes idle: 0xa0 (same owner) still counts at frame 100, not at 120 (no update for 120 frames).
        assert!(r.others_live(7, key, e, 0xb0, 100));
        assert!(!r.others_live(7, key, e, 0xb0, 120));
        r.prune(7, 120);
        assert!(!r.others_live(7, key, e, 0xb0, 121));
        // Another owner's script never holds this owner's END; tag 0 (no owner) counts any script.
        r.note(7, key, at(0xc0, 11_000_100, 121));
        assert!(!r.others_live(7, key, e, 0xb0, 122));
        assert!(r.others_live(7, key, 0, 0xb0, 122));
        assert!(r.others_live(7, key, 0, 0xc0, 122), "0xb0 is still in the registry");
    }

    #[test]
    fn identical_repeats_are_folded() {
        let mut f = Fold::default();
        assert_eq!(f.admit("line 31400100/0", 31_400_100, 0), (true, vec![]));
        assert_eq!(f.admit("END 31400100", 31_400_100, 0), (true, vec![]));
        for _ in 0..5 {
            assert_eq!(f.admit("line 31400100/0", 31_400_100, 0), (false, vec![]));
            assert_eq!(f.admit("END 31400100", 31_400_100, 0), (false, vec![]));
        }
        assert_eq!(f.admit("line 31400100/1", 31_400_100, 1), (true, vec![(31_400_100, 0, 5)]));
    }
}
