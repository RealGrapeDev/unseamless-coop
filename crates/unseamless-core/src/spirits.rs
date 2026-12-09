//! Spirit Ashes in co-op (docs/plans/2026-12-08/06-spirit-ashes-in-co-op.md, PORT item 148): the pure decisions.
//!
//! Static facts (2.7.2.0, read-only, in our own words): the Spirit Calling Bell is usable only while the summon state
//! is not -1, and with no spirit out that needs a rebirth monument's talk script to have set the current stone (talk
//! command 122) and the player to hold a SpEffect whose row has stateInfo 373. The monument's script asks talk env 234
//! ("a multiplayer session is on") every round; in our sessions it always read 1. Own spirits are spawned into this
//! game's own block of 10 entries of the spirit set, numbered by the session slot (host 0, a guest its own); in our
//! sessions a guest's slot read 255, which refuses every spawn. A partner's spirit copy is created at the owner's
//! handle (inside the owner's block), so two games with different slots never share an entry.

use std::ops::Range;
use std::time::{Duration, Instant};

/// The rebirth monument's talk ESD (seen in every build 24 log).
pub const STONE_ESD_SEED: u32 = 2000;
/// Talk questions only a monument's script asks (its BuddyStoneParam ids and its "near the stone" lookup).
pub const STONE_QUESTIONS: [u32; 3] = [206, 207, 214];
/// "A multiplayer session is on".
pub const MULTIPLAYER_QUESTION: u32 = 234;
/// The monument's "the player is in the stone's range" question.
pub const NEAR_QUESTION: u32 = 214;
/// How long a stone set by a monument's command waits for the game's own stateInfo-373 effect before the test answers
/// yes in a session.
pub const STATE_373_WAIT: Duration = Duration::from_secs(1);
/// How fresh the monument's last "near" answer must be for the stateInfo-373 answer (the stone only latches).
pub const NEAR_FRESH: Duration = Duration::from_secs(2);
/// Entries per player in the spirit set, and the highest slot the spawn accepts.
pub const BLOCK: usize = 10;
pub const MAX_SLOT: u8 = 5;
/// A slot the host took back from a guest that left is not given to another guest for this long (the leaver's spirit
/// copies on other games are cleaned up first, see [`ghost_due`]).
pub const SLOT_REUSE: Duration = Duration::from_secs(10);
/// A guest waits this long for the host's slot word before it ranks itself (an older host sends none).
pub const HOST_SLOT_WAIT: Duration = Duration::from_secs(10);
/// The member list must have stayed the same this long before a guest ranks itself (no host word).
pub const LIST_STABLE: Duration = Duration::from_secs(5);
/// A spirit copy whose owner no longer resolves here is a ghost after this long when a member left since its owner was
/// last seen, and after [`GHOST_AFTER_ALONE`] otherwise.
pub const GHOST_AFTER: Duration = Duration::from_secs(5);
pub const GHOST_AFTER_ALONE: Duration = Duration::from_secs(30);

/// Whether a talk question marks the asking script as a monument's (206, 207, 214).
pub fn learns_stone(question: u32) -> bool {
    STONE_QUESTIONS.contains(&question)
}

/// Whether a talk ESD id is a monument's: the seed, or one learned from its questions.
pub fn is_stone_esd(id: u32, learned: &[u32]) -> bool {
    id == STONE_ESD_SEED || learned.contains(&id)
}

/// The answer env 234 gets: `Some(0)` ("not in multiplayer") for a monument's script in a session with the monuments
/// open and an answer that is not 0 already; `None` leaves the game's answer.
pub fn rewrite_234(session: bool, answer: i32, open: bool, stone: bool) -> Option<i32> {
    (session && open && stone && answer != 0).then_some(0)
}

/// Whether the stateInfo-373 test answers yes although the effect is absent: only in a session with the monuments open,
/// for a stone set by a monument's command, while the monument says the player is near, when the effect was never seen
/// since that stone was set, and once the stone has waited [`STATE_373_WAIT`].
pub fn answer_373(open: bool, session: bool, stone_set_by_esd: bool, near: bool, seen_373: bool, since_set: Duration) -> bool {
    open && session && stone_set_by_esd && near && !seen_373 && since_set >= STATE_373_WAIT
}

/// Lines of a counted rewrite: #1-5, then every 10,000th.
pub fn count_line(n: u32) -> bool {
    n <= 5 || n.is_multiple_of(10_000)
}

/// A guest's spirit slot: 1 + its rank among the session's guests by Steam id (`members` = (id, is host); this game's
/// own id is counted even when the list does not hold it). None when the rank would pass [`MAX_SLOT`] or the own id is
/// not known (0).
pub fn guest_slot(own: u64, members: &[(u64, bool)]) -> Option<u8> {
    if own == 0 {
        return None;
    }
    let mut guests: Vec<u64> = members.iter().filter(|(id, host)| !host && *id != 0).map(|(id, _)| *id).collect();
    if !guests.contains(&own) {
        guests.push(own);
    }
    guests.sort_unstable();
    guests.dedup();
    let rank = guests.iter().position(|&id| id == own)?;
    u8::try_from(rank + 1).ok().filter(|&s| s <= MAX_SLOT)
}

/// The slot the spawn uses: the game's own answer when the spawn takes it (below 6), else the guest's slot when known.
pub fn spawn_slot(original: u8, guest: Option<u8>) -> u8 {
    match guest {
        Some(s) if original > MAX_SLOT && s <= MAX_SLOT => s,
        _ => original,
    }
}

/// The host's spirit slots for its guests (decision 4 as built after the review): a guest keeps the slot it was given
/// for as long as it stays; a new guest (lowest Steam id first) gets the lowest slot 1-5 that no guest holds and that
/// is not cooling ([`SLOT_REUSE`]); a guest that left gives its slot up. `held` = (guest id, slot) as given so far.
pub fn assign_slots(held: &[(u64, u8)], guests: &[u64], cooling: &[u8]) -> Vec<(u64, u8)> {
    let mut out: Vec<(u64, u8)> = held.iter().copied().filter(|(id, _)| guests.contains(id)).collect();
    let mut new: Vec<u64> = guests.iter().copied().filter(|&id| id != 0 && !out.iter().any(|(h, _)| *h == id)).collect();
    new.sort_unstable();
    new.dedup();
    for id in new {
        if let Some(slot) = (1..=MAX_SLOT).find(|s| !out.iter().any(|(_, h)| h == s) && !cooling.contains(s)) {
            out.push((id, slot));
        }
    }
    out
}

/// The slot a guest's spawn uses: the host's word when it came; with no word after [`HOST_SLOT_WAIT`] as a client
/// (an older host), the guest's own rank once the member list has been stable [`LIST_STABLE`]; else none yet (the
/// game's own answer stands: the spawn is refused as in build 24).
pub fn choose_guest_slot(host_given: Option<u8>, rank: Option<u8>, client_for: Duration, list_stable_for: Duration) -> Option<u8> {
    match host_given {
        Some(s) if (1..=MAX_SLOT).contains(&s) => Some(s),
        _ if client_for >= HOST_SLOT_WAIT && list_stable_for >= LIST_STABLE => rank,
        _ => None,
    }
}

/// The 32-bit word a 64-bit id or handle travels as in a progress word's id (both halves folded).
pub fn fold(v: u64) -> u32 {
    (v ^ (v >> 32)) as u32
}

/// Whether a spirit copy whose owner's character no longer resolves here is a ghost to delete: only once its owner
/// was seen resolving here (so a game where owners never resolve deletes nothing), then after [`GHOST_AFTER`] if a
/// member left meanwhile, else after [`GHOST_AFTER_ALONE`].
pub fn ghost_due(owner_seen: bool, missing_for: Option<Duration>, member_left: bool) -> bool {
    let after = if member_left { GHOST_AFTER } else { GHOST_AFTER_ALONE };
    owner_seen && missing_for.is_some_and(|m| m >= after)
}

/// The spirit set's entries a slot's own spirits are spawned into.
pub fn own_block(slot: u8) -> Range<usize> {
    let start = (usize::from(slot) + 2) * BLOCK;
    start..start + BLOCK
}

/// What a partner's spirit create finds at its handle on this game.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EntryKind {
    /// Nothing there.
    Free,
    /// This game's own spirit.
    OwnSpirit,
    /// This game's main player.
    MainPlayer,
    /// A copy of the same owner's spirit (a ghost or a re-send): replaced.
    SameOwnerCopy,
    /// A copy of another player's spirit.
    OtherOwnerCopy,
    /// Anything that is not a spirit copy (Torrent, an enemy, an NPC).
    NotACopy,
}

/// What sits at a create's handle, from what the receiver can read.
pub fn entry_kind(found: bool, main_player: bool, own_spirit: bool, spirit: bool, same_owner: bool) -> EntryKind {
    if !found {
        EntryKind::Free
    } else if main_player {
        EntryKind::MainPlayer
    } else if own_spirit {
        EntryKind::OwnSpirit
    } else if !spirit {
        EntryKind::NotACopy
    } else if same_owner {
        EntryKind::SameOwnerCopy
    } else {
        EntryKind::OtherOwnerCopy
    }
}

/// Whether a create is dropped (no delete read): everything but a free entry or a copy of the same owner.
pub fn drop_create(entry: EntryKind) -> bool {
    !matches!(entry, EntryKind::Free | EntryKind::SameOwnerCopy)
}

/// Whether a dropped create waits for its entry to free (then this game asks the owner to send it again).
pub fn waits_for_room(entry: EntryKind) -> bool {
    matches!(entry, EntryKind::OwnSpirit | EntryKind::OtherOwnerCopy)
}

// Spec docs/plans/2026-12-09/03-spirits-seen-on-both-games.md (PORT item 160; switch `spirit_create_any_block`
// reserved): the 0x4E reader's per-element check, as the game decides it (static, 2.7.2.0, read-only, in our own words).
// The element's +4 is the summoner's block (the sender fills it from its own player's block, override first); the check
// refuses -1 and the three Colosseum blocks (m45_00, m45_01, m45_02) and accepts every other block. The plan read it the
// other way round; the probe lines say what really refuses a create.

/// The Colosseum blocks the game's element check refuses (area 45, blocks 0-2).
pub const COLOSSEUM_BLOCKS: [i32; 3] = [0x2D00_0000, 0x2D01_0000, 0x2D02_0000];

/// The game's own verdict on a 0x4E element's block (pure): -1 and the Colosseum blocks refused.
pub fn game_accepts_create_block(block: i32) -> bool {
    block != -1 && !COLOSSEUM_BLOCKS.contains(&block)
}

/// The probe's words for one element check: what the game answered and, for a refusal, the rule that refused it.
pub fn create_block_words(block: i32, verdict: bool) -> &'static str {
    match (verdict, game_accepts_create_block(block)) {
        (true, true) => "passes",
        (false, false) if block == -1 => "refuses it (no block: -1)",
        (false, false) => "refuses it (a Colosseum block)",
        (true, false) => "passes (not the charted rule: research again)",
        (false, true) => "refuses it (not the charted rule: research again)",
    }
}

// Spec docs/plans/2026-12-09b/12-spirits-created-from-the-kept-record.md (PORT item 181; switch
// `spirit_create_any_block` built): when this game's 0x4E reader refuses a create, or no create read came for a handle
// within 1 s of the owner's own copy of the record (sent over our side channel, kind 78), this game calls the create read
// itself with that record. Static (2.7.2.0, read-only, our own words): the sender's record and the reader's parsed
// element are the same 0x48-byte type (both are appended to the message's list by the same element copy), and the
// create read takes `(BuddyMan, &element)` with BuddyMan = WorldChrMan+0x1E538, read in the same per-frame step.

/// The record's length (the create read's element).
pub const RECORD_LEN: usize = 0x48;
/// A refusal by the reader this recent makes a kept record due at once.
pub const REFUSAL_FRESH: Duration = Duration::from_secs(1);
/// A kept record with no game create for its handle is due after this long.
pub const FALLBACK_WAIT: Duration = Duration::from_secs(1);
/// A kept record older than this is never used (the spirit may be gone on its owner's game by now).
pub const FALLBACK_KEEP: Duration = Duration::from_secs(5);
/// A handle the game created here is remembered this long (a record arriving after the game's own create, or after
/// that spirit was already removed again, creates nothing).
pub const GAME_CREATE_MEMORY: Duration = Duration::from_secs(30);
/// Records kept at once.
pub const FALLBACK_MAX: usize = 16;

/// Whether a kept record is due for the fallback create (pure): never once the game created its handle; never after
/// [`FALLBACK_KEEP`]; at once after a reader refusal within [`REFUSAL_FRESH`]; else after [`FALLBACK_WAIT`].
pub fn fallback_create_due(refused_ago: Option<Duration>, record_age: Duration, created: bool) -> bool {
    if created || record_age > FALLBACK_KEEP {
        return false;
    }
    refused_ago.is_some_and(|d| d <= REFUSAL_FRESH) || record_age >= FALLBACK_WAIT
}

/// The records this game keeps for the fallback, by handle, and the handles the game created itself (pure book).
#[derive(Clone, Debug, Default)]
pub struct Fallbacks {
    kept: Vec<(u64, Instant)>,
    created: Vec<(u64, Instant)>,
}

impl Fallbacks {
    /// A record for `handle` arrived (a newer one replaces the older). False when the game already created that handle
    /// recently (nothing kept).
    pub fn keep(&mut self, handle: u64, now: Instant) -> bool {
        self.forget_old(now);
        if self.created.iter().any(|(h, _)| *h == handle) {
            return false;
        }
        self.kept.retain(|(h, _)| *h != handle);
        if self.kept.len() >= FALLBACK_MAX {
            self.kept.remove(0);
        }
        self.kept.push((handle, now));
        true
    }

    /// The game's own create read ran for `handle`: its kept record is dropped, and a later one creates nothing.
    pub fn game_created(&mut self, handle: u64, now: Instant) {
        self.kept.retain(|(h, _)| *h != handle);
        self.created.retain(|(h, _)| *h != handle);
        self.created.push((handle, now));
        if self.created.len() > FALLBACK_MAX * 2 {
            self.created.remove(0);
        }
    }

    /// The handles due now, taken out of the book (each falls back once); stale ones are dropped.
    pub fn take_due(&mut self, now: Instant, refused_at: Option<Instant>) -> Vec<u64> {
        self.forget_old(now);
        let refused_ago = refused_at.map(|t| now.saturating_duration_since(t));
        let mut due = Vec::new();
        self.kept.retain(|(h, at)| {
            let age = now.saturating_duration_since(*at);
            if fallback_create_due(refused_ago, age, false) {
                due.push(*h);
                false
            } else {
                age <= FALLBACK_KEEP
            }
        });
        due
    }

    /// Whether a record waits for `handle`.
    pub fn waiting(&self, handle: u64) -> bool {
        self.kept.iter().any(|(h, _)| *h == handle)
    }

    /// The kept handles (the caller checks each against its characters).
    pub fn handles(&self) -> Vec<u64> {
        self.kept.iter().map(|(h, _)| *h).collect()
    }

    fn forget_old(&mut self, now: Instant) {
        self.created.retain(|(_, at)| now.saturating_duration_since(*at) <= GAME_CREATE_MEMORY);
    }
}

/// Kind 78's `who`: the record as hex (144 characters; the id carries the handle folded).
pub fn record_word(record: &[u8; RECORD_LEN]) -> String {
    record.iter().map(|b| format!("{b:02x}")).collect()
}

/// Kind 78's `who` read back (None: not a whole record).
pub fn parse_record_word(who: &str) -> Option<[u8; RECORD_LEN]> {
    if who.len() != RECORD_LEN * 2 || !who.is_ascii() {
        return None;
    }
    let mut out = [0u8; RECORD_LEN];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&who[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// A record's handle (+8) and owner (+0x10) and block (+4).
pub fn record_fields(record: &[u8; RECORD_LEN]) -> (u64, u64, i32) {
    let u64_at = |o: usize| u64::from_le_bytes(record[o..o + 8].try_into().unwrap_or_default());
    let block = i32::from_le_bytes(record[4..8].try_into().unwrap_or([0xFF; 4]));
    (u64_at(8), u64_at(0x10), block)
}

/// The reader's verdict words for its probe line (pure): what refused the message, from the hooks' counts.
pub fn reader_words(accepted: bool, parses: u32, parse_failed: bool, checks_failed: u32, left: i32) -> &'static str {
    match (accepted, parse_failed, checks_failed, left) {
        (true, ..) => "accepted",
        (false, true, ..) => "refused (a parse)",
        (false, false, c, _) if c > 0 => "refused (the element check)",
        (false, false, 0, l) if l != 0 && parses > 0 => "refused (bytes left over)",
        _ => "refused (step unknown)",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spec 2026-12-09/03 research (PORT item 160): the element check refuses only -1 and the Colosseum blocks; the
    /// plan's dungeon (m31_03) and the open world pass it.
    #[test]
    fn the_game_refuses_only_minus_one_and_the_colosseum() {
        assert!(!game_accepts_create_block(-1));
        for b in COLOSSEUM_BLOCKS {
            assert!(!game_accepts_create_block(b), "{b:#x}");
        }
        for b in [0x1F03_0000, 0x3C2A_2400, 0x0A00_0000, 0x0B0A_0000, 0x2D03_0000, 0] {
            assert!(game_accepts_create_block(b), "{b:#x}");
        }
    }

    /// The probe names the refusal, and says when the game answered against the charted rule.
    #[test]
    fn the_check_probe_names_the_refusal() {
        assert_eq!(create_block_words(0x1F03_0000, true), "passes");
        assert_eq!(create_block_words(-1, false), "refuses it (no block: -1)");
        assert_eq!(create_block_words(0x2D01_0000, false), "refuses it (a Colosseum block)");
        assert!(create_block_words(0x1F03_0000, false).contains("research again"));
        assert!(create_block_words(-1, true).contains("research again"));
    }

    #[test]
    fn stone_esds_are_learned_from_206_207_214() {
        assert!(learns_stone(206) && learns_stone(207) && learns_stone(214));
        assert!(!learns_stone(234) && !learns_stone(15) && !learns_stone(60) && !learns_stone(213));
        assert!(is_stone_esd(2000, &[]));
        assert!(!is_stone_esd(2001, &[]));
        assert!(is_stone_esd(2001, &[2001]));
    }

    #[test]
    fn rewrite_only_234_on_a_stone_in_a_session() {
        assert_eq!(rewrite_234(true, 1, true, true), Some(0));
        assert_eq!(rewrite_234(false, 1, true, true), None, "solo: the game's answer");
        assert_eq!(rewrite_234(true, 1, false, true), None, "summons off or the switch off");
        assert_eq!(rewrite_234(true, 1, true, false), None, "not a monument: left vanilla");
        assert_eq!(rewrite_234(true, 0, true, true), None, "already 0");
        assert!(count_line(1) && count_line(5) && !count_line(6) && count_line(10_000) && !count_line(10_001));
    }

    #[test]
    fn answer_373_after_1_s_only() {
        let s = Duration::from_millis(1000);
        assert!(answer_373(true, true, true, true, false, s));
        assert!(!answer_373(true, true, true, true, false, Duration::from_millis(999)));
        assert!(!answer_373(true, false, true, true, false, s), "never in solo");
        assert!(!answer_373(false, true, true, true, false, s));
        assert!(!answer_373(true, true, false, true, false, s), "the stone must come from a monument's command");
        assert!(!answer_373(true, true, true, false, false, s), "the stone only latches: the monument must say near");
        assert!(!answer_373(true, true, true, true, true, s), "never once 373 arrived with the stone");
    }

    #[test]
    fn a_guest_takes_its_own_block() {
        // Host 0 (the game's answer), two guests ranked by id.
        let members = [(50, true), (30, false), (70, false)];
        assert_eq!(guest_slot(30, &members), Some(1));
        assert_eq!(guest_slot(70, &members), Some(2));
        // The own id missing from the list still counts.
        assert_eq!(guest_slot(80, &members), Some(3));
        assert_eq!(guest_slot(0, &members), None);
        // Six guests: the sixth has no slot.
        let many: Vec<(u64, bool)> = (1..=6).map(|i| (i, false)).collect();
        assert_eq!(guest_slot(5, &many), Some(5));
        assert_eq!(guest_slot(6, &many), None);
        // The spawn keeps any answer it takes; 255 becomes the guest's slot.
        assert_eq!(spawn_slot(0, Some(2)), 0);
        assert_eq!(spawn_slot(3, Some(2)), 3);
        assert_eq!(spawn_slot(255, Some(2)), 2);
        assert_eq!(spawn_slot(255, None), 255);
        assert_eq!(own_block(0), 20..30);
        assert_eq!(own_block(1), 30..40);
        assert_eq!(own_block(5), 70..80);
        assert!(own_block(0).end <= own_block(1).start);
    }

    #[test]
    fn a_host_given_slot_stays_and_a_freed_one_cools() {
        // Two guests: lowest id first.
        let a = assign_slots(&[], &[70, 30], &[]);
        assert_eq!(a, vec![(30, 1), (70, 2)]);
        // A guest with a lower id joins later: the others keep their slots.
        let b = assign_slots(&a, &[70, 30, 10], &[]);
        assert_eq!(b, vec![(30, 1), (70, 2), (10, 3)]);
        // Guest 30 leaves: its slot cools and is not given to the next guest at once.
        let c = assign_slots(&b, &[70, 10, 20], &[1]);
        assert_eq!(c, vec![(70, 2), (10, 3), (20, 4)]);
        // Six guests: the sixth gets none.
        let d = assign_slots(&[], &[1, 2, 3, 4, 5, 6], &[]);
        assert_eq!(d.len(), 5);
        assert!(!d.iter().any(|(id, _)| *id == 6));
        // The guest's choice: the host's word first; an older host's silence -> its rank once the list is stable.
        let s = Duration::from_secs;
        assert_eq!(choose_guest_slot(Some(3), Some(1), s(0), s(0)), Some(3));
        assert_eq!(choose_guest_slot(None, Some(1), s(9), s(9)), None, "waits for the host's word");
        assert_eq!(choose_guest_slot(None, Some(1), s(10), s(4)), None, "the list just changed");
        assert_eq!(choose_guest_slot(None, Some(1), s(10), s(5)), Some(1));
        assert_eq!(choose_guest_slot(Some(9), None, s(0), s(0)), None);
        assert_eq!(fold(0x0000_0001_0000_0002), 3);
    }

    #[test]
    fn a_copy_whose_owner_left_is_a_ghost() {
        let s = |v| Some(Duration::from_secs(v));
        assert!(!ghost_due(false, s(60), true), "an owner never seen here: nothing is deleted");
        assert!(!ghost_due(true, None, true), "the owner resolves");
        assert!(!ghost_due(true, s(4), true));
        assert!(ghost_due(true, s(5), true), "a member left: 5 s");
        assert!(!ghost_due(true, s(29), false));
        assert!(ghost_due(true, s(30), false), "nobody left: 30 s");
    }

    #[test]
    fn own_spirit_or_horse_is_never_deleted_by_a_create() {
        assert!(!drop_create(entry_kind(false, false, false, false, false)));
        assert_eq!(entry_kind(true, false, true, true, false), EntryKind::OwnSpirit);
        assert!(drop_create(EntryKind::OwnSpirit));
        assert!(drop_create(entry_kind(true, true, false, false, false)));
        // Torrent or any character that is not a spirit copy.
        assert_eq!(entry_kind(true, false, false, false, true), EntryKind::NotACopy);
        assert!(drop_create(EntryKind::NotACopy));
        assert!(drop_create(EntryKind::OtherOwnerCopy));
        assert!(!drop_create(entry_kind(true, false, false, true, true)), "the same owner's ghost is replaced");
        assert!(waits_for_room(EntryKind::OwnSpirit) && waits_for_room(EntryKind::OtherOwnerCopy));
        assert!(!waits_for_room(EntryKind::NotACopy) && !waits_for_room(EntryKind::MainPlayer));
    }

    /// Spec 2026-12-09b/12 decision 2: a refused 0x4E makes the kept record due at once, and it falls back once; with no
    /// refusal the record waits 1 s for the game's own create; a stale record is dropped.
    #[test]
    fn a_refused_create_falls_back_once() {
        let t0 = Instant::now();
        let mut book = Fallbacks::default();
        assert!(book.keep(7, t0));
        assert_eq!(book.take_due(t0 + Duration::from_millis(100), None), Vec::<u64>::new(), "waits for the game");
        assert_eq!(book.take_due(t0 + Duration::from_millis(200), Some(t0 + Duration::from_millis(150))), vec![7]);
        assert!(book.take_due(t0 + Duration::from_millis(300), Some(t0 + Duration::from_millis(150))).is_empty(), "once");
        assert!(book.keep(8, t0));
        assert_eq!(book.take_due(t0 + Duration::from_millis(1100), None), vec![8], "no game create within 1 s");
        assert!(book.keep(9, t0));
        assert!(book.take_due(t0 + Duration::from_secs(6), None).is_empty(), "too old");
        assert!(!book.waiting(9));
        assert!(fallback_create_due(Some(Duration::from_millis(900)), Duration::from_millis(10), false));
        assert!(!fallback_create_due(Some(Duration::from_millis(1100)), Duration::from_millis(10), false));
        assert!(!fallback_create_due(Some(Duration::ZERO), Duration::from_secs(6), false));
    }

    /// Spec 2026-12-09b/12: the game's own create read for a handle cancels its record, also one that arrives later.
    #[test]
    fn a_game_create_cancels_the_fallback() {
        let t0 = Instant::now();
        let mut book = Fallbacks::default();
        assert!(book.keep(7, t0));
        book.game_created(7, t0 + Duration::from_millis(300));
        assert!(!book.waiting(7));
        assert!(book.take_due(t0 + Duration::from_secs(2), Some(t0 + Duration::from_secs(2))).is_empty());
        assert!(!book.keep(7, t0 + Duration::from_secs(3)), "a late record after the game's create");
        assert!(book.keep(7, t0 + Duration::from_secs(40)), "a later summon at the same handle");
        assert!(!fallback_create_due(Some(Duration::ZERO), Duration::from_secs(2), true));
        assert_eq!(reader_words(true, 1, false, 0, 0), "accepted");
        assert_eq!(reader_words(false, 1, true, 0, 0), "refused (a parse)");
        assert_eq!(reader_words(false, 1, false, 1, 0), "refused (the element check)");
        assert_eq!(reader_words(false, 1, false, 0, 3), "refused (bytes left over)");
        assert_eq!(reader_words(false, 0, false, 0, 0), "refused (step unknown)");
    }

    /// Spec 2026-12-09b/12: the record's wire form (kind 78) round-trips whole, and only a whole record reads back.
    #[test]
    fn the_record_round_trips() {
        let mut rec = [0u8; RECORD_LEN];
        for (i, b) in rec.iter_mut().enumerate() {
            *b = (i * 7) as u8;
        }
        rec[4..8].copy_from_slice(&0x1F02_0000i32.to_le_bytes());
        rec[8..16].copy_from_slice(&0x1234_5678_9abc_def0u64.to_le_bytes());
        let word = record_word(&rec);
        assert_eq!(word.len(), RECORD_LEN * 2);
        assert!(word.len() <= crate::protocol::MAX_PROGRESS_NAME);
        assert_eq!(parse_record_word(&word), Some(rec));
        assert_eq!(parse_record_word(&word[2..]), None);
        assert_eq!(parse_record_word(&word.replace('0', "g")), None);
        let (handle, _, block) = record_fields(&rec);
        assert_eq!(handle, 0x1234_5678_9abc_def0);
        assert_eq!(block, 0x1F02_0000);
    }
}
