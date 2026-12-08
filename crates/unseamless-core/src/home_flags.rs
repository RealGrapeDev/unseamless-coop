//! Co-op progress written into a guest's own world survives a quit (docs/plans/2026-12-08/11-co-op-progress-survives-
//! a-quit.md, PORT item 153): the pure part. The cdylib's flag_sync drives it.
//!
//! A guest's game writes the flags another's world changed into its own world at once (flag_sync's `home_write`), but
//! those writes reach the disk only with the game's next save. Two nets keep them: a save asked for shortly after the
//! writes ([`save_due`]), and a journal beside the logs, `pending-home-flags.txt`, append-only and compacted at the
//! first load of each run:
//! - `w|seq|flag|0/1|unix ms|run|owner`: a co-op write into the own world ([`PendingFlag`]);
//! - `x|seq|flag|owner`: the flag changed after the writes with a lower `seq` (the player's own later progress, a
//!   script, the game's reset): those writes are superseded, the newer state wins;
//! - `k|seq|owner`: a save finished after the writes up to `seq`: they are on disk.
//!
//! `owner` is `slot|class|play ms|name` ([`Owner`]): the character's save slot, starting class, play time and name. A
//! name alone is not a character (several characters may share one, and every Steam account of the install shares the
//! file): a line is only ever this character's when slot, class and name match and the loaded character has played
//! at least as long as the character had when the line's run began ([`is_same_character`]). A write line carries
//! that run-start play time; a mark carries the play time when it was made.
//!
//! At the first load of a new run, the writes still standing (not saved, not superseded) whose flag does not read as
//! written are written again ([`plan`]). The sequence is one counter for the whole file ([`next_seq`]), so the marks of
//! every run compare with every write. The name is always the last field (it may hold a `|`).

use std::time::Duration;

/// A save is asked for this long after the last co-op write (a burst of writes gets one save).
pub const SAVE_DEBOUNCE: Duration = Duration::from_secs(2);
/// A save is asked for at the latest this long after the first unsaved write, however long the burst lasts.
pub const SAVE_MAX_WAIT: Duration = Duration::from_secs(10);
/// Our own save requests are at least this far apart (a host opening a chest every few seconds would otherwise ask
/// for a full save every few seconds); the journal covers a quit in between.
pub const SAVE_MIN_GAP: Duration = Duration::from_secs(30);
/// A later load of the same character may read up to this much less play time than the line's run start (that run read
/// it a little after its load: at the first frame at home when the name was not readable in the load).
pub const PLAY_SLACK_MS: u32 = 60_000;
/// The file's name, beside the logs folder.
pub const FILE_NAME: &str = "pending-home-flags.txt";

/// A character as the journal knows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    pub name: String,
    /// The save slot (`GameMan+0xAC0`).
    pub slot: i32,
    /// The starting class (PlayerGameData `archetype`; never changes for a character).
    pub class: u8,
    /// Play time in milliseconds: on a write line, the character's at the start of the run that wrote it; on a mark,
    /// the character's when it was made; for a loaded character, the loaded save's.
    pub play_ms: u32,
}

impl Owner {
    /// Same name, save slot and starting class (it may still be another character made in that slot since).
    pub fn same_slot(&self, other: &Owner) -> bool {
        self.name == other.name && self.slot == other.slot && self.class == other.class
    }
}

/// `at` (a loaded character, or the character a mark was made for) can be the character that wrote a line owned by
/// `line`: same name, slot and class, and `at` has played at least as long as `line`'s run start (any save of that
/// character made since has; a character made again in the slot, or another Steam account's, almost never has).
pub fn is_same_character(line: &Owner, at: &Owner) -> bool {
    line.same_slot(at) && at.play_ms.saturating_add(PLAY_SLACK_MS) >= line.play_ms
}

/// One co-op write into the own world.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingFlag {
    pub flag: u32,
    pub on: bool,
    /// When it was written (Unix time in milliseconds; informational).
    pub at_ms: u64,
    /// The run (process) that wrote it.
    pub run: String,
    pub seq: u64,
    /// The character it belongs to.
    pub owner: Owner,
}

/// One journal line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    Write(PendingFlag),
    /// `flag` changed after every write of it with a lower sequence.
    Superseded { flag: u32, seq: u64, by: Owner },
    /// A save of `by` finished after every write up to `seq`.
    Saved { seq: u64, by: Owner },
}

impl Line {
    pub fn seq(&self) -> u64 {
        match self {
            Line::Write(p) => p.seq,
            Line::Superseded { seq, .. } | Line::Saved { seq, .. } => *seq,
        }
    }

    pub fn owner(&self) -> &Owner {
        match self {
            Line::Write(p) => &p.owner,
            Line::Superseded { by, .. } | Line::Saved { by, .. } => by,
        }
    }
}

/// A name or run as one field of one line (no line break; a `|` only in the name, the last field).
fn one_line(s: &str) -> String {
    s.replace(['\r', '\n'], " ")
}

fn encode_owner(o: &Owner) -> String {
    format!("{}|{}|{}|{}", o.slot, o.class, o.play_ms, one_line(&o.name))
}

fn decode_owner(s: &str) -> Option<Owner> {
    let mut parts = s.splitn(4, '|');
    let slot: i32 = parts.next()?.parse().ok()?;
    let class = parts.next()?.parse().ok()?;
    let play_ms = parts.next()?.parse().ok()?;
    let name = parts.next()?.to_string();
    (slot >= 0 && !name.is_empty()).then_some(Owner { name, slot, class, play_ms })
}

pub fn encode(line: &PendingFlag) -> String {
    format!(
        "w|{}|{}|{}|{}|{}|{}",
        line.seq,
        line.flag,
        u8::from(line.on),
        line.at_ms,
        one_line(&line.run).replace('|', "_"),
        encode_owner(&line.owner)
    )
}

pub fn decode(s: &str) -> Option<PendingFlag> {
    match decode_line(s)? {
        Line::Write(p) => Some(p),
        _ => None,
    }
}

pub fn encode_line(line: &Line) -> String {
    match line {
        Line::Write(p) => encode(p),
        Line::Superseded { flag, seq, by } => format!("x|{seq}|{flag}|{}", encode_owner(by)),
        Line::Saved { seq, by } => format!("k|{seq}|{}", encode_owner(by)),
    }
}

/// A line of the file, or `None` (a torn or foreign line is skipped).
pub fn decode_line(s: &str) -> Option<Line> {
    let s = s.trim_end_matches(['\r', '\n']);
    let (kind, rest) = s.split_once('|')?;
    match kind {
        "w" => {
            let mut parts = rest.splitn(6, '|');
            let seq = parts.next()?.parse().ok()?;
            let flag: u32 = parts.next()?.parse().ok()?;
            let on = match parts.next()? {
                "0" => false,
                "1" => true,
                _ => return None,
            };
            let at_ms = parts.next()?.parse().ok()?;
            let run = parts.next()?.to_string();
            let owner = decode_owner(parts.next()?)?;
            (flag != 0 && !run.is_empty()).then_some(Line::Write(PendingFlag { flag, on, at_ms, run, seq, owner }))
        }
        "x" => {
            let mut parts = rest.splitn(3, '|');
            let seq = parts.next()?.parse().ok()?;
            let flag: u32 = parts.next()?.parse().ok()?;
            let by = decode_owner(parts.next()?)?;
            (flag != 0).then_some(Line::Superseded { flag, seq, by })
        }
        "k" => {
            let (seq, by) = rest.split_once('|')?;
            Some(Line::Saved { seq: seq.parse().ok()?, by: decode_owner(by)? })
        }
        _ => None,
    }
}

/// Every line of a file's text that decodes, in order.
pub fn parse(text: &str) -> Vec<Line> {
    text.lines().filter_map(decode_line).collect()
}

/// The next sequence number after every line of the journal (1 for an empty one).
pub fn next_seq(journal: &[Line]) -> u64 {
    journal.iter().map(Line::seq).max().map_or(1, |m| m + 1)
}

/// Whether our save request is due: [`SAVE_DEBOUNCE`] after the last unsaved write or [`SAVE_MAX_WAIT`] after the first,
/// and at least [`SAVE_MIN_GAP`] after our last request (`None`: none yet).
pub fn save_due(since_first_write: Duration, since_last_write: Duration, since_last_request: Option<Duration>) -> bool {
    (since_last_write >= SAVE_DEBOUNCE || since_first_write >= SAVE_MAX_WAIT) && since_last_request.is_none_or(|r| r >= SAVE_MIN_GAP)
}

/// A write still waiting (unread at a load, or a re-apply that did not take) written again after a save mark that would
/// otherwise cover it: the same write with a new sequence number.
pub fn carried(p: &PendingFlag, seq: u64) -> PendingFlag {
    PendingFlag { seq, ..p.clone() }
}

fn saved_by_mark(journal: &[Line], p: &PendingFlag) -> bool {
    journal.iter().any(|l| matches!(l, Line::Saved { seq, by } if *seq >= p.seq && is_same_character(&p.owner, by)))
}

fn superseded_by_mark(journal: &[Line], p: &PendingFlag) -> bool {
    journal.iter().any(
        |l| matches!(l, Line::Superseded { flag, seq, by } if *flag == p.flag && *seq > p.seq && is_same_character(&p.owner, by)),
    )
}

/// The loaded character's writes, the last one per flag (in sequence order).
pub fn pending(journal: &[Line], loaded: &Owner) -> Vec<PendingFlag> {
    let mut out: Vec<PendingFlag> = Vec::new();
    for line in journal {
        if let Line::Write(p) = line
            && is_same_character(&p.owner, loaded)
        {
            match out.iter_mut().find(|q| q.flag == p.flag) {
                Some(q) if q.seq <= p.seq => *q = p.clone(),
                Some(_) => {}
                None => out.push(p.clone()),
            }
        }
    }
    out.sort_by_key(|p| p.seq);
    out
}

/// What the first load of a run does with one character's writes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Every distinct flag the journal holds for the character.
    pub total: usize,
    /// Written again now.
    pub reapply: Vec<PendingFlag>,
    /// Standing, and the save already reads them as written.
    pub written: Vec<u32>,
    /// Standing, and unreadable now: kept for a later load.
    pub unread: Vec<PendingFlag>,
    /// Covered by a confirmed save.
    pub saved: Vec<u32>,
    /// Changed since by something else (the player's newer state wins).
    pub superseded: Vec<u32>,
    /// Write lines with this name that are not this character's (another slot or class, or a character that has
    /// played less than the line's run start): neither written nor dropped.
    pub foreign: usize,
}

impl Plan {
    /// The writes that stay in the journal after this load: the ones written again and the unreadable ones (written or
    /// saved ones are on disk; superseded ones are not wanted any more).
    pub fn keep(&self) -> Vec<PendingFlag> {
        let mut keep: Vec<PendingFlag> = self.reapply.iter().chain(self.unread.iter()).cloned().collect();
        keep.sort_by_key(|p| p.seq);
        keep
    }
}

pub fn plan(journal: &[Line], loaded: &Owner, reads: &dyn Fn(u32) -> Option<bool>) -> Plan {
    let pending = pending(journal, loaded);
    let foreign = journal
        .iter()
        .filter(|l| matches!(l, Line::Write(p) if p.owner.name == loaded.name && !is_same_character(&p.owner, loaded)))
        .count();
    let mut plan = Plan { total: pending.len(), foreign, ..Plan::default() };
    for p in pending {
        if saved_by_mark(journal, &p) {
            plan.saved.push(p.flag);
        } else if superseded_by_mark(journal, &p) {
            plan.superseded.push(p.flag);
        } else {
            match reads(p.flag) {
                Some(v) if v == p.on => plan.written.push(p.flag),
                Some(_) => plan.reapply.push(p),
                None => plan.unread.push(p),
            }
        }
    }
    plan
}

/// The writes to make again for the loaded character: standing, and the flag reads as the other state (`reads`
/// answers `None` for an unreadable flag: not written, the line waits).
pub fn to_reapply(journal: &[Line], loaded: &Owner, reads: &dyn Fn(u32) -> Option<bool>) -> Vec<PendingFlag> {
    plan(journal, loaded, reads).reapply
}

/// The journal without what is settled: the standing writes only (not covered by a save or superseded mark of the
/// same character, and not followed by a later write of the flag in the same slot); every mark is absorbed.
pub fn compact(journal: &[Line]) -> Vec<Line> {
    let mut out: Vec<PendingFlag> = Vec::new();
    for line in journal {
        let Line::Write(p) = line else { continue };
        let later = journal.iter().any(|l| matches!(l, Line::Write(q) if q.flag == p.flag && q.seq > p.seq && q.owner.same_slot(&p.owner)));
        if !later && !saved_by_mark(journal, p) && !superseded_by_mark(journal, p) {
            out.push(p.clone());
        }
    }
    out.sort_by_key(|p| p.seq);
    out.into_iter().map(Line::Write).collect()
}

/// The text of a journal (one line each, `\n`).
pub fn text(journal: &[Line]) -> String {
    journal.iter().map(|l| format!("{}\n", encode_line(l))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A character: name, slot 2, class 4, play time `play_s` seconds.
    fn who(name: &str, play_s: u32) -> Owner {
        Owner { name: name.to_string(), slot: 2, class: 4, play_ms: play_s * 1000 }
    }

    /// A write of `name` from a run that began at 100 s of play time.
    fn w(seq: u64, flag: u32, on: bool, name: &str) -> PendingFlag {
        PendingFlag { flag, on, at_ms: 1_765_180_000_000 + seq, run: "1796716410-10848".to_string(), seq, owner: who(name, 100) }
    }

    fn saved(seq: u64, name: &str) -> Line {
        Line::Saved { seq, by: who(name, 200) }
    }

    fn sup(flag: u32, seq: u64, name: &str) -> Line {
        Line::Superseded { flag, seq, by: who(name, 200) }
    }

    #[test]
    fn line_round_trip() {
        let p = w(7, 18_000_542, true, "Tar|nished");
        assert_eq!(decode(&encode(&p)), Some(p.clone()));
        let off = w(8, 532, false, "A");
        assert_eq!(decode(&encode(&off)), Some(off.clone()));
        for line in [Line::Write(p), sup(9910, 12, "A|b"), saved(30, "A")] {
            assert_eq!(decode_line(&encode_line(&line)), Some(line.clone()));
            assert_eq!(decode_line(&format!("{}\r\n", encode_line(&line))), Some(line));
        }
        // A line break in a name never makes two lines.
        let odd = w(9, 1, true, "a\nb");
        assert_eq!(encode(&odd).lines().count(), 1);
        // Torn or foreign lines are skipped (and lines with no slot, class and play time: a name alone is no owner).
        for bad in [
            "",
            "w|1|2",
            "w|x|2|1|0|r|2|4|0|n",
            "w|1|0|1|0|r|2|4|0|n",
            "w|1|5|2|0|r|2|4|0|n",
            "w|1|5|1|0||2|4|0|n",
            "w|1|5|1|0|r|n",
            "w|1|5|1|0|r|-1|4|0|n",
            "w|1|5|1|0|r|2|4|0|",
            "k|1|",
            "k|1|A",
            "x|1|5",
            "q|1|2|n",
        ] {
            assert_eq!(decode_line(bad), None, "{bad}");
        }
        assert_eq!(decode(&encode_line(&saved(1, "A"))), None);
        let journal = parse("w|1|9910|1|5|r|2|4|100000|A\ngarbage\nk|1|2|4|200000|A\n");
        assert_eq!(journal.len(), 2);
        assert_eq!(next_seq(&journal), 2);
        assert_eq!(next_seq(&[]), 1);
        assert_eq!(parse(&text(&journal)), journal);
    }

    #[test]
    fn save_debounced_2_s() {
        let s = Duration::from_secs;
        let ms = Duration::from_millis;
        // One write: due 2 s after it.
        assert!(!save_due(ms(1_999), ms(1_999), None));
        assert!(save_due(s(2), s(2), None));
        // A later write moves it.
        assert!(!save_due(ms(2_500), ms(1_500), None));
        assert!(save_due(s(3), s(2), None));
        // A burst that never pauses gets its save 10 s after the first write.
        assert!(!save_due(ms(9_900), ms(400), None));
        assert!(save_due(s(10), ms(500), None));
        // Our own requests stay 30 s apart, whatever the writes do.
        assert!(!save_due(s(10), s(5), Some(s(29))));
        assert!(save_due(s(10), s(5), Some(s(30))));
        assert!(!save_due(s(1), s(1), Some(s(300))));
    }

    #[test]
    fn only_missing_flags_are_reapplied() {
        let pending = [w(1, 9910, true, "A"), w(2, 530, true, "A"), w(3, 532, false, "A"), w(4, 1735, true, "A")];
        // 9910 already on, 530 off (lost), 532 on (lost: the line turned it off), 1735 unreadable.
        let reads = |f: u32| match f {
            9910 => Some(true),
            530 => Some(false),
            532 => Some(true),
            _ => None,
        };
        let journal: Vec<Line> = pending.iter().cloned().map(Line::Write).collect();
        let a = who("A", 150);
        let again: Vec<u32> = to_reapply(&journal, &a, &reads).iter().map(|p| p.flag).collect();
        assert_eq!(again, vec![530, 532]);
        let plan = plan(&journal, &a, &reads);
        assert_eq!(plan.total, 4);
        assert_eq!(plan.reapply.iter().map(|p| p.flag).collect::<Vec<_>>(), vec![530, 532]);
        assert_eq!(plan.written, vec![9910]);
        assert_eq!(plan.unread.iter().map(|p| p.flag).collect::<Vec<_>>(), vec![1735]);
        assert_eq!(plan.keep().iter().map(|p| p.flag).collect::<Vec<_>>(), vec![530, 532, 1735]);
        // Another name's lines are never this one's.
        assert_eq!(super::plan(&journal, &who("B", 150), &reads), Plan::default());
        // The last write of a flag wins: on then off, reading on, is written off again.
        let journal = [Line::Write(w(1, 530, true, "A")), Line::Write(w(2, 530, false, "A"))];
        let plan = super::plan(&journal, &a, &|_| Some(true));
        assert_eq!(plan.total, 1);
        assert_eq!(plan.reapply, vec![w(2, 530, false, "A")]);
    }

    #[test]
    fn a_line_older_than_the_last_save_is_not_reapplied() {
        let journal = [
            Line::Write(w(1, 10_010_502, true, "A")),
            Line::Write(w(2, 9103, true, "A")),
            saved(2, "A"),
            Line::Write(w(3, 9910, true, "A")),
            // Another character's save says nothing about A.
            saved(9, "B"),
        ];
        let reads = |_| Some(false);
        let a = who("A", 150);
        let again: Vec<u32> = to_reapply(&journal, &a, &reads).iter().map(|p| p.flag).collect();
        assert_eq!(again, vec![9910]);
        let plan = plan(&journal, &a, &reads);
        assert_eq!(plan.saved, vec![10_010_502, 9103]);
        assert_eq!(plan.reapply.len(), 1);
    }

    #[test]
    fn a_flag_changed_since_by_own_progress_is_not_reapplied() {
        let journal = [
            Line::Write(w(1, 532, true, "A")),
            Line::Write(w(2, 530, true, "A")),
            // The player's own later progress turned 532 off after its write.
            sup(532, 3, "A"),
            // A mark older than a write does not touch it.
            sup(530, 1, "A"),
            // Another character's mark says nothing about A.
            sup(530, 5, "B"),
        ];
        let reads = |_| Some(false);
        let a = who("A", 150);
        let again: Vec<u32> = to_reapply(&journal, &a, &reads).iter().map(|p| p.flag).collect();
        assert_eq!(again, vec![530]);
        let plan = plan(&journal, &a, &reads);
        assert_eq!(plan.superseded, vec![532]);
        // A write after the mark stands again.
        let mut later = journal.to_vec();
        later.push(Line::Write(w(4, 532, true, "A")));
        let again: Vec<u32> = to_reapply(&later, &a, &reads).iter().map(|p| p.flag).collect();
        assert_eq!(again, vec![530, 532]);
    }

    #[test]
    fn compact_drops_saved_and_superseded_lines() {
        let journal = [
            Line::Write(w(1, 100, true, "A")),
            Line::Write(w(2, 200, true, "A")),
            saved(2, "A"),
            Line::Write(w(3, 300, true, "A")),
            Line::Write(w(4, 400, true, "A")),
            sup(400, 5, "A"),
            Line::Write(w(6, 300, false, "A")),
            Line::Write(w(7, 500, true, "B")),
            saved(1, "B"),
        ];
        let kept = compact(&journal);
        assert_eq!(kept, vec![Line::Write(w(6, 300, false, "A")), Line::Write(w(7, 500, true, "B"))]);
        // Compacting again changes nothing, and the counter goes on past every line that was dropped only if one stays.
        assert_eq!(compact(&kept), kept);
        assert_eq!(next_seq(&kept), 8);
        assert!(compact(&[saved(3, "A")]).is_empty());
    }

    #[test]
    fn another_character_with_the_same_name_gets_nothing() {
        // Character A (slot 2, class 4) wrote a boss flag in a run that began at 100 s of play; no save confirmed it.
        let journal = vec![Line::Write(w(1, 9103, true, "A"))];
        let reads = |_| Some(false);
        // The same character, loaded from the save made before (or after) the write: re-applied.
        assert_eq!(to_reapply(&journal, &who("A", 100), &reads).len(), 1);
        assert_eq!(to_reapply(&journal, &who("A", 5_000), &reads).len(), 1);
        // A little less play time (the run read it a few seconds after its load) is still A.
        assert_eq!(to_reapply(&journal, &who("A", 45), &reads).len(), 1);
        // Another slot, another class, or a character in A's slot that has played less than A had: nothing is written,
        // nothing dropped.
        let other_slot = Owner { slot: 3, ..who("A", 5_000) };
        let other_class = Owner { class: 9, ..who("A", 5_000) };
        let made_again = who("A", 30);
        for other in [other_slot, other_class, made_again] {
            let plan = plan(&journal, &other, &reads);
            assert!(plan.reapply.is_empty() && plan.unread.is_empty() && plan.saved.is_empty(), "{other:?}");
            assert_eq!(plan.total, 0);
            assert_eq!(plan.foreign, 1);
            assert_eq!(compact(&journal), journal);
        }
        // A save of another character with that name and slot (played less than A's run start) says nothing about A.
        let mut j = journal.clone();
        j.push(Line::Saved { seq: 5, by: Owner { play_ms: 1_000, ..who("A", 0) } });
        assert_eq!(to_reapply(&j, &who("A", 150), &reads).len(), 1);
        assert_eq!(compact(&j), journal);
        // A's own later save does.
        j.push(saved(6, "A"));
        assert!(to_reapply(&j, &who("A", 150), &reads).is_empty());
        assert!(compact(&j).is_empty());
    }

    #[test]
    fn a_line_kept_unread_stays_after_a_later_save() {
        // Run 2's load could not read 1041350700, so its line was kept; the run then confirmed a save up to sequence 9.
        let kept = w(3, 1_041_350_700, true, "A");
        let mut journal = vec![Line::Write(kept.clone()), Line::Write(w(9, 530, true, "A")), saved(9, "A")];
        let a = who("A", 300);
        // Without being carried, the mark would cover it: lost.
        assert!(to_reapply(&journal, &a, &|_| Some(false)).is_empty());
        // Carried past the mark (written again with the next sequence), the next run's load still writes it.
        journal.push(Line::Write(carried(&kept, 10)));
        let again = to_reapply(&journal, &a, &|_| Some(false));
        assert_eq!(again.iter().map(|p| (p.flag, p.seq)).collect::<Vec<_>>(), vec![(1_041_350_700, 10)]);
        assert_eq!(compact(&journal), vec![Line::Write(carried(&kept, 10))]);
    }
}
