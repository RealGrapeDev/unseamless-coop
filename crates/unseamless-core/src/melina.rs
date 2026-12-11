//! Melina's offer accepted on the host reaches the guest's own save whole: the pure decisions behind the cdylib's
//! `flag_sync/melina_share.rs` (docs/plans/2026-12-06/06-melina-shared-outcome.md, live switch `melina_share`).
//!
//! Build 21's session (test 7) left the guest's own save with the whistle and none of the meeting or acceptance flags:
//! 951 and 953 (event 950's own "met" flags) came on right after the host's rest reset and were never sent (the load
//! settle window), 4680 and 4681 (the acceptance, set by Talk) reached only the guest's per-world view, and the whistle
//! (lot 100000) was copied into its own save. At home its own event 950 played a first meeting again and Melina's talk
//! found the whistle already owned (the NG+ line). So the host sends one bundle at the acceptance, and the guest writes
//! the whole accepted state into its own save: the whistle first, the flags after it (never 951 without the whistle).
//!
//! Owner decision 2 reversed (2026-12-06, live switch `melina_share_guest_first`): "the guest accepting melinas offer
//! themselves, should accept it for the host as well." A guest's own acceptance in another's world sends one bundle to
//! the host, which takes it into its own save by the same steps (waiting while its own grace conversation is open), and
//! then passes it on to its guests through its own host-first path. 951 / 953 reaching the host this way is an
//! owner-approved exception to the main story's host -> guest rule (PORT item 85), for the bundle's listed ids only.
//! Guest-first review (2026-12-06): the send has three triggers (the award, the award `items_both` skips, the talk's own
//! 4680), kept to one bundle; an unanswered send is kept and sent again at the next link to the same host; a bundle's
//! origin (from a guest) travels with it, so only a guest's acceptance taken by the host shows the host's message or is
//! passed on; a second bundle for the same character merges instead of resetting the take.
//!
//! Kept here so the rules are tested on the host; the cdylib only reads and writes the game's flags.

use std::time::{Duration, Instant};

/// Melina's gift lot (the Spectral Steed Whistle), awarded by the grace talk at the acceptance.
pub const MELINA_LOT: u32 = 100_000;
/// The whistle lot's own flag (its `getItemFlagId`; build 21's logs: on in the award with 710520).
pub const WHISTLE_FLAG: u32 = 60_100;
/// The meeting flag of event 950 (on: no first meeting at a grace).
pub const MET: u32 = 951;
/// The acceptance flag set by Melina's talk.
pub const ACCEPTED: u32 = 4681;
/// The ids a bundle may carry: 951 and 953 (event 950's own "done" flags), 4680 and 4681 (the acceptance).
pub const BUNDLE_IDS: [u32; 4] = [951, 953, 4680, 4681];
/// The grace conversation's own state (the rest menu's and Melina's offer's working flags): set and cleared by each
/// game's own grace talk, never progress. Never shared, never written home (with `melina_share`).
pub const GRACE_TALK_IDS: [u32; 10] = [4651, 4652, 4653, 4655, 4656, 4698, 9000, 9001, 9020, 9021];

/// The host's acceptance: who accepted, and which of [`BUNDLE_IDS`] read on in the host's game at the award.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bundle {
    pub name: String,
    pub ids: Vec<u32>,
}

/// A character name as it goes into a bundle or the pending file: no separators of either.
fn clean(name: &str) -> String {
    name.chars().map(|c| if matches!(c, '|' | '\t' | '\r' | '\n') { ' ' } else { c }).collect()
}

/// The bundle's text: `name|951,953,4680,4681` (the ids in the order given; none: `name|`).
pub fn encode(b: &Bundle) -> String {
    let ids: Vec<String> = b.ids.iter().map(u32::to_string).collect();
    format!("{}|{}", clean(&b.name), ids.join(","))
}

/// A bundle's text read back: ids only from [`BUNDLE_IDS`], each at most once; anything else is `None` (a message of
/// another layout is never written into a save).
pub fn decode(s: &str) -> Option<Bundle> {
    let (name, list) = s.rsplit_once('|')?;
    let mut ids = Vec::new();
    if !list.is_empty() {
        for part in list.split(',') {
            let id = part.trim().parse::<u32>().ok()?;
            if !BUNDLE_IDS.contains(&id) || ids.contains(&id) {
                return None;
            }
            ids.push(id);
        }
    }
    Some(Bundle { name: name.to_string(), ids })
}

/// The pending file's line: the character that received it, a tab, the bundle (a bundle waits for its own character
/// only: build 18's unnamed own-world queue landed on another character).
pub fn file_line(own: &str, b: &Bundle) -> String {
    file_entry(own, b, false)
}

/// The pending file's line with its origin: `from_guest` (a guest's own acceptance this game took as the host) adds a
/// third field `guest`, so the host's message and its pass-on survive a restart and never follow a bundle this
/// character got as a guest (guest-first review). A line without it reads as build 22's (not from a guest).
pub fn file_entry(own: &str, b: &Bundle, from_guest: bool) -> String {
    let mark = if from_guest { "\tguest" } else { "" };
    format!("{}\t{}{mark}", clean(own), encode(b))
}

/// The pending file's line read back: (the character it is for, the bundle).
pub fn parse_file_line(line: &str) -> Option<(String, Bundle)> {
    parse_file_entry(line).map(|(own, b, _)| (own, b))
}

/// The pending file's line read back with its origin: (the character it is for, the bundle, from a guest). A third
/// field other than `guest` does not read (never taken).
pub fn parse_file_entry(line: &str) -> Option<(String, Bundle, bool)> {
    let (own, rest) = line.trim_end_matches(['\r', '\n']).split_once('\t')?;
    if own.is_empty() {
        return None;
    }
    let (bundle, from_guest) = match rest.split_once('\t') {
        Some((b, "guest")) => (b, true),
        Some(_) => return None,
        None => (rest, false),
    };
    Some((own.to_string(), decode(bundle)?, from_guest))
}

/// The pending file's text with `own`'s line replaced by `line` (`None`: taken out), every other character's line (and
/// any line that does not read) kept as it is. One line per character.
pub fn replace_line(text: &str, own: &str, line: Option<&str>) -> String {
    let own = clean(own);
    let mut out: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter(|l| parse_file_entry(l).is_none_or(|(name, _, _)| name != own))
        .collect();
    if let Some(line) = line {
        out.push(line);
    }
    out.iter().map(|l| format!("{l}\n")).collect()
}

/// The bundle waiting for `own` in the pending file's text, if any.
pub fn line_for(text: &str, own: &str) -> Option<Bundle> {
    entry_for(text, own).map(|(b, _)| b)
}

/// The bundle waiting for `own` in the pending file's text, with its origin (from a guest), if any.
pub fn entry_for(text: &str, own: &str) -> Option<(Bundle, bool)> {
    let own = clean(own);
    text.lines().filter_map(parse_file_entry).find(|(name, _, _)| *name == own).map(|(_, b, g)| (b, g))
}

/// Two bundles kept for the same character (pure): one pending, the ids of both (in [`BUNDLE_IDS`] order), from a
/// guest if either is; the name of a guest's bundle over this game's own or its host's (the host's message names the
/// guest). Guest-first review: a second bundle (the host's pass-on reaching the accepting guest, a guest's resend
/// reaching the host) never resets a take under way (the whistle already given, a write still waiting).
pub fn merge(old: &Bundle, old_from_guest: bool, new: &Bundle, new_from_guest: bool) -> (Bundle, bool) {
    let ids = BUNDLE_IDS.iter().copied().filter(|id| old.ids.contains(id) || new.ids.contains(id)).collect();
    let name = if new_from_guest && !old_from_guest { new.name.clone() } else { old.name.clone() };
    (Bundle { name, ids }, old_from_guest || new_from_guest)
}

/// What a guest does with a pending bundle this frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Take {
    /// This save already has the meeting, the acceptance and the whistle: nothing is taken.
    AlreadyAccepted,
    /// The whistle is not in this save and was not given yet: give it (and nothing else this frame).
    NeedWhistle,
    /// Wait (a read failed, or the whistle was given and does not read yet): no flag is written.
    WaitWhistle,
    /// The whistle is here: write these ids (the listed ones that do not read on yet; none left = complete).
    Write(Vec<u32>),
}

/// The step for a pending bundle (pure). `own_951` / `own_4681`: this character's own save; `whistle_flag`: the
/// whistle lot's flag in its own save; `whistle_given`: this mod gave the whistle for this bundle already; `ids`: the
/// bundle's; `own`: whether an id reads on here (world view and own save).
///
/// Build 22 review: 951 and 4681 alone are not the accepted state. Build 21's host set 4681 by Talk 10 s before the
/// award (4680, the whistle and its flag came together), and build 20's host had 951 and 4681 on after a talk that never
/// gave the whistle (a decline). So "already accepted" also needs the whistle's flag; without it the whistle is given,
/// and once given the flags still off (4680) are written as for any other save.
///
/// Guest-first review fix: "already accepted" also needs every listed id to read on. 951, 4681 and the whistle with
/// 4680 (or 953) still off in the own save (a home write that did not read back on the frame before, after a restart
/// that forgot `whistle_given`, or a second bundle for the same character) writes the ids still off instead of
/// dropping the bundle with them missing for good.
pub fn receive(
    own_951: Option<bool>,
    own_4681: Option<bool>,
    whistle_flag: Option<bool>,
    whistle_given: bool,
    ids: &[u32],
    own: impl Fn(u32) -> Option<bool>,
) -> Take {
    if !whistle_given && own_951 == Some(true) && own_4681 == Some(true) && whistle_flag == Some(true) {
        let mut off = Vec::new();
        for &id in ids {
            match own(id) {
                Some(true) => {}
                Some(false) => off.push(id),
                None => return Take::WaitWhistle,
            }
        }
        return if off.is_empty() { Take::AlreadyAccepted } else { Take::Write(off) };
    }
    let (Some(_), Some(_), Some(whistle)) = (own_951, own_4681, whistle_flag) else {
        return Take::WaitWhistle;
    };
    if !whistle {
        return if whistle_given { Take::WaitWhistle } else { Take::NeedWhistle };
    }
    let mut off = Vec::new();
    for &id in ids {
        match own(id) {
            Some(true) => {}
            Some(false) => off.push(id),
            None => return Take::WaitWhistle,
        }
    }
    Take::Write(off)
}

// ---- A guest-first acceptance reaches the host too (owner 2026-12-06, live switch `melina_share_guest_first`) ------

/// This game's part in the session, as the bundle rules see it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The session's host (lobby Host): its own world, its own save.
    Host,
    /// A guest (lobby Client).
    Guest,
    /// Not in a session.
    Alone,
}

/// What an award of Melina's lot by this game's own grace talk means here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AwardStep {
    /// Not Melina's lot, `melina_share` off, not in a session, or an award this mod made itself (the whistle of a bundle
    /// or a copy it is taking: never shared again, so nothing echoes): nothing here; build 21's gift copy rules apply.
    Ignore,
    /// The host's own acceptance: one bundle to the guests, then build 21's gift copy.
    HostShares,
    /// A guest's own acceptance in another's world: kept whole in its own save, never a gift copy; `send`: also one
    /// bundle to the host (`melina_share_guest_first`).
    GuestKeeps { send: bool },
    /// A guest's own acceptance in its own world: its own save has it; nothing sent.
    GuestAtHome,
}

/// The step for an award of `lot` by this game's talk (pure). `away`: in another's world; `ours`: this mod made the
/// award (applying a bundle or a copy).
pub fn award_step(lot: u32, role: Role, away: bool, share: bool, guest_first: bool, ours: bool) -> AwardStep {
    if lot != MELINA_LOT || !share || ours {
        return AwardStep::Ignore;
    }
    match role {
        Role::Host => AwardStep::HostShares,
        Role::Guest if away => AwardStep::GuestKeeps { send: guest_first },
        Role::Guest => AwardStep::GuestAtHome,
        Role::Alone => AwardStep::Ignore,
    }
}

/// Whether this game takes a bundle another game sent (pure): a guest takes the host's (`melina_share`); the host takes
/// a guest's only with `melina_share_guest_first` too.
pub fn takes_bundle(role: Role, share: bool, guest_first: bool) -> bool {
    share
        && match role {
            Role::Guest => true,
            Role::Host => guest_first,
            Role::Alone => false,
        }
}

/// The longest a take waits for this game's own grace conversation to close. Build 21's host log (live, test 7): for
/// Melina's offer at Gatefront 9000 read on from the sit to the conversation's end (38.5 s; the award 28.4 s after the
/// sit), 4651 / 4653 from the scene's end until 10 s / 4.7 s after the award, and every grace conversation flag that came
/// on in that session went off again (a quick rest: 9000 for about 3 s). Past this time the take goes ahead (a flag that never clears must not keep the acceptance out of the save for good);
/// [`talk_award_is_double`] still stops the talk from giving a second whistle.
pub const TALK_WAIT_MAX: Duration = Duration::from_secs(180);

/// Whether a trigger of this guest's own acceptance sends a bundle to the host (pure): a guest in another's world, both
/// switches; not when one was sent for this acceptance a moment ago (`recent`: within [`SEND_ONCE`]) or one to the
/// same host still waits for its answer (`unanswered`; it is sent again at the next link instead, [`resend_step`]).
///
/// Guest-first review: the award is not the only trigger. A guest whose own save already has the whistle (it accepted,
/// or took a host's bundle, with another host) gets no award in a new host's world: `items_both::award_is_double`
/// skips it before the original, so the award hook never reaches the share. Its talk's own 4680 (set by Talk in the
/// same frame as the award, build 21's host log) and the skipped award are triggers too; this rule keeps them to one
/// bundle.
pub fn guest_sends(role: Role, away: bool, share: bool, guest_first: bool, recent: bool, unanswered: bool) -> bool {
    role == Role::Guest && away && share && guest_first && !recent && !unanswered
}

/// Two triggers this close are the same acceptance (the award and its 4680 come in one frame).
pub const SEND_ONCE: Duration = Duration::from_secs(60);

/// A guest's acceptance sent to the host and not answered yet (guest-first review: progress frames are resent on four
/// ticks only, so a host that crashed, quit or re-linked in that moment never got it). Kept in memory and in
/// `pending-melina-out.txt` under the guest's character name; sent again at each new link to the same host until a
/// bundle comes back from it, at most [`SEND_TRIES_MAX`] times in all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outgoing {
    /// [`host_tag`] of the host it was sent to (never the Steam ID itself).
    pub host: u64,
    pub bundle: Bundle,
    /// Sends so far (the first one included).
    pub tries: u32,
}

/// The most times one acceptance is sent to its host (the first send and four new links).
pub const SEND_TRIES_MAX: u32 = 5;

/// A partner's tag for the outgoing file (pure): a salted FNV-1a hash of its id, never 0. The file names no Steam ID;
/// the tag only tells "the same host" from "another one".
pub fn host_tag(peer: u64) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in b"unseamless-coop melina host".iter().chain(peer.to_le_bytes().iter()) {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h.max(1)
}

/// The outgoing file's line: the guest's character, the host's tag (16 hex digits), the sends so far, the bundle.
pub fn out_line(own: &str, o: &Outgoing) -> String {
    format!("{}\t{:016x}\t{}\t{}", clean(own), o.host, o.tries, encode(&o.bundle))
}

/// The outgoing file's line read back: (the character, the record).
pub fn parse_out_line(line: &str) -> Option<(String, Outgoing)> {
    let mut parts = line.trim_end_matches(['\r', '\n']).splitn(4, '\t');
    let own = parts.next().filter(|o| !o.is_empty())?;
    let host = u64::from_str_radix(parts.next()?, 16).ok().filter(|h| *h != 0)?;
    let tries = parts.next()?.parse::<u32>().ok()?;
    let bundle = decode(parts.next()?)?;
    Some((own.to_string(), Outgoing { host, bundle, tries }))
}

/// The outgoing file's text with `own`'s line replaced by `line` (`None`: taken out); other lines kept.
pub fn replace_out_line(text: &str, own: &str, line: Option<&str>) -> String {
    let own = clean(own);
    let mut out: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter(|l| parse_out_line(l).is_none_or(|(name, _)| name != own))
        .collect();
    if let Some(line) = line {
        out.push(line);
    }
    out.iter().map(|l| format!("{l}\n")).collect()
}

/// `own`'s outgoing record in the file's text, if any.
pub fn out_for(text: &str, own: &str) -> Option<Outgoing> {
    let own = clean(own);
    text.lines().filter_map(parse_out_line).find(|(name, _)| *name == own).map(|(_, o)| o)
}

/// What an unanswered outgoing record does at a new link (pure).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resend {
    /// Linked to another host (or not to the one it was sent to): kept for that host.
    Keep,
    /// The same host linked again: send it once more.
    Send,
    /// Sent [`SEND_TRIES_MAX`] times with no answer (a build 21 host, a host with a switch off, or one that had it
    /// already): dropped.
    GiveUp,
}

/// The step for an outgoing record when this guest links to the host tagged `linked` (pure).
pub fn resend_step(o: &Outgoing, linked: u64) -> Resend {
    if o.tries >= SEND_TRIES_MAX {
        Resend::GiveUp
    } else if o.host == linked {
        Resend::Send
    } else {
        Resend::Keep
    }
}

/// Whether a bundle from `from` answers this guest's outgoing record (pure): it came from the host it was sent to
/// (the host took it and passed it on, or accepted itself at about the same time).
pub fn answers(o: Option<&Outgoing>, from: u64) -> bool {
    o.is_some_and(|o| o.host == host_tag(from))
}

/// Whether the grace conversation reads open (pure): any of its flags on -> `Some(true)`; else any unread -> `None`;
/// else `Some(false)`.
pub fn talk_open(reads: impl IntoIterator<Item = Option<bool>>) -> Option<bool> {
    let mut unread = false;
    for r in reads {
        match r {
            Some(true) => return Some(true),
            None => unread = true,
            Some(false) => {}
        }
    }
    if unread { None } else { Some(false) }
}

/// Whether a pending bundle waits for this game's own grace conversation (pure): in its own world, with
/// `melina_share_guest_first` on, while it reads open (or cannot be read), for at most [`TALK_WAIT_MAX`]. The host's own
/// talk then never meets the accepted state half written: it either finishes its own offer first (its own award, then
/// [`receive`] answers [`Take::AlreadyAccepted`]) or finds the whole state at its next sitting (no meeting, no offer).
pub fn talk_holds(own_world: bool, guest_first: bool, open: Option<bool>, open_for: Duration) -> bool {
    own_world && guest_first && open != Some(false) && open_for < TALK_WAIT_MAX
}

/// The conversation wait's verdict for one look at a pending bundle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TalkWait {
    /// Not watched (another's world, or `melina_share_guest_first` off: build 22's path): go ahead.
    NotWatched,
    /// The conversation reads closed: go ahead (the open time starts again from zero).
    Closed,
    /// It reads open (or unread): wait.
    Open,
    /// It has read open for [`TALK_WAIT_MAX`]: go ahead anyway (the talk's award is skipped once the whistle is here).
    GoAhead,
}

/// One look at the own grace conversation for a pending take (pure): the new "open since" and the verdict. `since`:
/// when it first read open in this run of opens (None: it read closed last time, or never looked). In this game's own
/// world, with `melina_share_guest_first`, for every take there (the host taking a guest's acceptance, and a pending
/// line taken at home: the same talk would meet the same half-written state).
pub fn talk_wait(own_world: bool, guest_first: bool, open: Option<bool>, since: Option<Instant>, now: Instant) -> (Option<Instant>, TalkWait) {
    if !own_world || !guest_first {
        return (None, TalkWait::NotWatched);
    }
    if open == Some(false) {
        return (None, TalkWait::Closed);
    }
    let since = since.unwrap_or(now);
    let open_for = now.saturating_duration_since(since);
    let verdict = if talk_holds(own_world, guest_first, open, open_for) { TalkWait::Open } else { TalkWait::GoAhead };
    (Some(since), verdict)
}

/// Whether the grace talk's award of Melina's lot is skipped in this game's own world (pure): both switches, the
/// talk's own award (not this mod's), and the whistle lot's flag already on in its own save (a bundle taken first:
/// the host's take of a guest's acceptance, or a pending line taken at home past the conversation wait). Never a
/// second whistle; a guest in another's world has the same guard already (`items_both::award_is_double`).
/// Guest-first review: the own world, not only the host (a former guest's pending line taken at home had no guard).
pub fn talk_award_is_double(lot: u32, own_world: bool, share: bool, guest_first: bool, talk: bool, whistle_own: Option<bool>) -> bool {
    lot == MELINA_LOT && own_world && share && guest_first && talk && whistle_own == Some(true)
}

/// Whether a take step gave this save the acceptance (pure): the whistle given, or the meeting / acceptance flag
/// written. 953 or 4680 alone, written into a save that had 951, 4681 and the whistle already, completes an
/// acceptance that was there (nothing passed on, no message).
pub fn gives_acceptance(whistle_given: bool, written: &[u32]) -> bool {
    whistle_given || written.contains(&MET) || written.contains(&ACCEPTED)
}

/// Whether the whistle step shows the guest's item notice (pure): yes, unless the bundle is a guest's acceptance this
/// game took as the host with `melina_share_guest_first` (its message comes when the take is done, [`finish`]).
pub fn whistle_item_notice(guest_first: bool, from_guest: bool) -> bool {
    !(guest_first && from_guest)
}

/// What a finished take does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finish {
    /// The host's on-screen message ("{guest} accepted Melina's offer — ...").
    pub host_notice: bool,
    /// The host's own host-first path to its guests (the bundle, then the gift copy).
    pub pass_on: bool,
}

/// What a finished take does (pure). Only a guest's acceptance this game took as the host (`from_guest`, kept with the
/// pending bundle and its file line) and only when the take gave this save the acceptance (`took`,
/// [`gives_acceptance`]): the message also when the session ended meanwhile or after a restart (the host never saw it
/// happen); the pass-on only while this game hosts. A bundle this character got as a guest, or its own acceptance,
/// never shows the host's message and is never passed on, whatever the game is when it finishes (guest-first review).
/// The pass-on after a restart reaches the guests present then: the host's save changes at that moment, which is the
/// host-first rule; a guest who joins after it gets no catch-up (item 85).
pub fn finish(role: Role, share: bool, guest_first: bool, from_guest: bool, took: bool) -> Finish {
    let ours = share && guest_first && from_guest && took;
    Finish { host_notice: ours, pass_on: ours && role == Role::Host }
}

// ---- A guest's rest starts Melina's first meeting (docs/plans/2026-12-09b/11, PORT item 180, live switch
// `guest_rest_story`). On a guest, event 950 fails only "is my world" when joined in place (A), and after a load as a
// Client it never starts: common event 0 ends at its own-world guard (index 60) before its 2000[0] of 950 (index 156).
// B answers that guard "own world" on a client load and skips every other 2000[0] of event 0 after the guard; A answers
// 950's own "is my world" once the host said it is ready (kinds 70 / 71), until the followed world reset + 3 s.

/// Melina's first-meeting event.
pub const STORY_EVENT: u32 = 950;
/// The common event whose 2000[0] (slot 0, event 950) starts it.
pub const COMMON_EVENT: u32 = 0;
/// The slot word 950's init uses in common event 0.
pub const STORY_SLOT: u32 = 0;
/// A rest counts within this distance (m) of one of 950's graces (its own 3[3] radius).
pub const REST_REACH: f32 = 2.0;
/// After the followed world reset, event 950's "is my world" keeps answering 1 this long (the event waits 3 s).
pub const HELD_AFTER_RESET: Duration = Duration::from_secs(3);
/// A ready answer with no world reset after it holds this long at most.
pub const HELD_NO_RESET: Duration = Duration::from_secs(20);
/// After 951 came on for a held meeting, a scene must have started within this long (else the safety clears 9001 and
/// 9021 and tells the player).
pub const SCENE_SAFETY: Duration = Duration::from_secs(8);
/// The flags the safety clears (event 950's 2003[66] list, without 951 / 953, which stay the game's).
pub const SAFETY_CLEARS: [u32; 2] = [9001, 9021];

/// Whether common event 0's own-world guard (1003[14] "is my world (now)", operand 1, block -1) is answered "own world"
/// on this game (B, pure): switch 209 on, a session's guest, its own 951 read off, and the game's own answer "end"
/// (only a load into another's world answers it so; an own-world load answers 0 and stays vanilla).
pub fn client_load_answer(switch: bool, client: bool, met: Option<bool>, event: u32, block: u32, operand: u8, game_ends: bool) -> bool {
    switch && client && met == Some(false) && event == COMMON_EVENT && block == u32::MAX && operand == 1 && game_ends
}

/// Common event 0's last guard instruction (index 60 1003[14] "end if not in own world", index 61 1003[2] flag 2052):
/// the inits after it start only in own-world loads; those before it (900, 910, 1400-1403, 1600, 3040) start on clients
/// too.
pub const GUARD_END_INDEX: usize = 61;

/// Whether the 2000[0] (slot word, started event) that an event instance runs now at instruction `index` is skipped
/// (pure): only in a load where B answered common event 0's guard (`armed`), only that instance (event 0, block -1),
/// only an init positioned after the guard (`index` > [`GUARD_END_INDEX`]; unread: never), and never (slot 0, event
/// 950). Any other event's 2000 and every pre-guard init run.
pub fn story_init_skip(event: u32, block: u32, index: Option<usize>, slot: u32, init_event: u32, armed: bool) -> bool {
    armed
        && event == COMMON_EVENT
        && block == u32::MAX
        && index.is_some_and(|i| i > GUARD_END_INDEX)
        && !(slot == STORY_SLOT && init_event == STORY_EVENT)
}

/// Whether a guest's rest at one of 950's graces asks the host (kind 70, pure): switch on, a guest, its own 951 read
/// off (951 on: 950 ends at its first instruction, nothing to start), within [`REST_REACH`].
pub fn rest_story_asks(switch: bool, client: bool, met: Option<bool>, distance: f32) -> bool {
    switch && client && met == Some(false) && distance.is_finite() && distance <= REST_REACH
}

/// Why the host cannot let a guest's meeting start now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestBusy {
    Dead,
    Loading,
    Scene,
    Fight,
}

impl RestBusy {
    pub fn code(self) -> &'static str {
        match self {
            RestBusy::Dead => "dead",
            RestBusy::Loading => "loading",
            RestBusy::Scene => "scene",
            RestBusy::Fight => "fight",
        }
    }

    pub fn from_code(code: &str) -> Option<RestBusy> {
        [RestBusy::Dead, RestBusy::Loading, RestBusy::Scene, RestBusy::Fight].into_iter().find(|b| b.code() == code)
    }

    /// The guest's message after "Melina cannot come now: ".
    pub fn text(self) -> &'static str {
        match self {
            RestBusy::Dead => "your host has fallen",
            RestBusy::Loading => "your host is travelling",
            RestBusy::Scene => "your host is watching a scene",
            RestBusy::Fight => "your host is in battle",
        }
    }
}

/// The host's answer to a guest's rest (kind 71).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestAnswer {
    Ready,
    Busy(RestBusy),
}

/// What the host's game is doing when a guest's rest word comes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostView {
    pub alive: bool,
    pub loading: bool,
    pub scene: bool,
    pub fight: bool,
}

/// The host's answer (pure): ready unless it is loading, dead, in a scene or in a boss fight (in that order). The
/// host's own 951 is not asked: the guest's save decides (2026-12-09/01 decision 2).
pub fn rest_story_answer(v: HostView) -> RestAnswer {
    if v.loading {
        RestAnswer::Busy(RestBusy::Loading)
    } else if !v.alive {
        RestAnswer::Busy(RestBusy::Dead)
    } else if v.scene {
        RestAnswer::Busy(RestBusy::Scene)
    } else if v.fight {
        RestAnswer::Busy(RestBusy::Fight)
    } else {
        RestAnswer::Ready
    }
}

/// Kind 70's `who`: the rest's distance to the grace (the id is the grace's index in 950's list).
pub fn rest_word(distance: f32) -> String {
    format!("{distance:.2}")
}

/// Kind 70's `who` read back (None: not a distance).
pub fn parse_rest_word(who: &str) -> Option<f32> {
    who.parse::<f32>().ok().filter(|d| d.is_finite() && *d >= 0.0)
}

/// Kind 71's `who`: `ready <steam>` or `busy <steam> <why>` (the guest it answers).
pub fn answer_word(steam: u64, answer: RestAnswer) -> String {
    match answer {
        RestAnswer::Ready => format!("ready {steam}"),
        RestAnswer::Busy(why) => format!("busy {steam} {}", why.code()),
    }
}

/// Kind 71's `who` read back: (the guest it answers, the answer).
pub fn parse_answer_word(who: &str) -> Option<(u64, RestAnswer)> {
    let mut parts = who.split(' ');
    let kind = parts.next()?;
    let steam = parts.next()?.parse().ok()?;
    let answer = match kind {
        "ready" => RestAnswer::Ready,
        "busy" => RestAnswer::Busy(RestBusy::from_code(parts.next()?)?),
        _ => return None,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((steam, answer))
}

/// Whether a ready answer still holds event 950's "is my world" at 1 (pure, A): until the followed world reset +
/// [`HELD_AFTER_RESET`], or [`HELD_NO_RESET`] after the answer when no reset came.
pub fn held_rest_verdict(ready_for: Duration, since_reset: Option<Duration>) -> bool {
    match since_reset {
        Some(d) => d <= HELD_AFTER_RESET,
        None => ready_for <= HELD_NO_RESET,
    }
}

/// Whether the meeting's safety acts (pure): 951 came on [`SCENE_SAFETY`] ago or longer and no scene started on this
/// game since the ready answer.
pub fn scene_safety_due(met_for: Option<Duration>, scene_seen: bool) -> bool {
    !scene_seen && met_for.is_some_and(|d| d >= SCENE_SAFETY)
}

// ---- Spec 2026-12-11/04 (`rest_story_scene_ask`, switch 241): the guest's own 950 asks the host for its 0x68 ----
//
// Build 27 live (host 22:47:28.55): the guest's own 950 reached its 2002[3] (cutscene 60420005, key 0x3b6) after the
// host's ready answer; on a guest that step stores ONE wait and returns 1, and only a host 0x68 {950, key, cutscene}
// resumes it. The host never sends one for a guest's 950, so the guest sat at the grace until the host rested itself
// 5.2 s later. Now the guest asks once (progress kind 79, `who` = [`scene_word`]) and the host sends the 0x68 without
// playing it; the guest's scene is a follower scene, so the host also sends the early 0x66 (frees its end step) and
// passes the guest's skip on as 0x39.

/// Event 950's cutscenes: 6042000N, one per grace.
pub const STORY_CUTSCENES: std::ops::RangeInclusive<i32> = 60_420_000..=60_420_007;
/// The host sends only for a guest it answered ready this long ago at most (the guest's ready answer keeps as long).
pub const SCENE_READY_KEEP: Duration = Duration::from_secs(60);
/// The host's own 950 reached its scene step this recently: the host's own 0x68 already went (or goes) to every guest.
pub const OWN_STORY_RECENT: Duration = Duration::from_secs(60);
/// The guest drops a second 0x68 for 950 this long after its ask, once its own wait is used (no double play).
pub const SECOND_DROP_KEEP: Duration = Duration::from_secs(60);
/// The host's 0x66 for the guest's scene goes at the guest's start word, or this long after the 0x68 when no word came.
pub const SCENE_END_FALLBACK: Duration = Duration::from_secs(5);
/// The host forgets a sent scene this long after its 0x68.
pub const SCENE_RECORD_KEEP: Duration = Duration::from_secs(120);

/// Whether this guest's own event 950 step asks the host for the scene's 0x68 (pure): switch 241 on, a session's guest,
/// event 950, a fresh ready answer for this rest, not asked yet for that answer, and the game stored its one wait for
/// this very event (a 0x68 for a running event with no stored wait would sit at the head of the guest's queue).
pub fn scene_ask_due(switch: bool, client: bool, event_id: u32, answered_ready: bool, already_asked: bool, wait_stored: bool) -> bool {
    switch && client && event_id == STORY_EVENT && answered_ready && !already_asked && wait_stored
}

/// Why the host does not send a guest's scene (kind 79).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneRefuse {
    /// Switch 241 is off on the host.
    Off,
    /// This game is not the host.
    NotHost,
    /// Not event 950, or not one of its cutscenes.
    NotStory,
    /// No ready answer to this guest in the last [`SCENE_READY_KEEP`], or that answer's scene was sent already.
    NoReady,
    /// The host plays a scene itself (its own skip and end would reach the guest's scene).
    Scene,
    /// The host's own 950 reached its scene step in the last [`OWN_STORY_RECENT`] (its own 0x68 went to every guest).
    Own950,
    /// More than this guest is in the session: the 0x68 goes to every member, and another guest's 950 would queue or
    /// play it.
    MoreGuests,
}

impl SceneRefuse {
    pub fn text(self) -> &'static str {
        match self {
            SceneRefuse::Off => "rest_story_scene_ask is off here",
            SceneRefuse::NotHost => "this game is not the host",
            SceneRefuse::NotStory => "not event 950's scene",
            SceneRefuse::NoReady => "no unused ready answer to this guest in the last 60 s",
            SceneRefuse::Scene => "the host plays a scene",
            SceneRefuse::Own950 => "the host's own 950 reached its scene in the last 60 s",
            SceneRefuse::MoreGuests => "another guest is in the session (the 0x68 goes to every member)",
        }
    }
}

/// What the host reads when a guest's kind 79 comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneAsk {
    pub switch: bool,
    pub host: bool,
    pub event: u32,
    pub cutscene: i32,
    /// The age of this guest's unused ready answer (None: none).
    pub ready_age: Option<Duration>,
    pub host_scene_busy: bool,
    /// Since the host's own 950 last reached its scene step (None: not seen).
    pub own_story_ago: Option<Duration>,
    /// The asking guest is the only other member.
    pub only_guest: bool,
}

/// The host's verdict on a guest's kind 79 (pure, checked in this order).
pub fn scene_send(a: SceneAsk) -> Result<(), SceneRefuse> {
    if !a.switch {
        Err(SceneRefuse::Off)
    } else if !a.host {
        Err(SceneRefuse::NotHost)
    } else if a.event != STORY_EVENT || !STORY_CUTSCENES.contains(&a.cutscene) {
        Err(SceneRefuse::NotStory)
    } else if a.ready_age.is_none_or(|d| d > SCENE_READY_KEEP) {
        Err(SceneRefuse::NoReady)
    } else if a.host_scene_busy {
        Err(SceneRefuse::Scene)
    } else if a.own_story_ago.is_some_and(|d| d <= OWN_STORY_RECENT) {
        Err(SceneRefuse::Own950)
    } else if !a.only_guest {
        Err(SceneRefuse::MoreGuests)
    } else {
        Ok(())
    }
}

/// The spec's boolean form of [`scene_send`].
pub fn scene_send_ok(a: SceneAsk) -> bool {
    scene_send(a).is_ok()
}

/// Kind 79's `who`: the event's key (its +0x38, which the guest's consumer matches) and the cutscene id.
pub fn scene_word(key: u32, cutscene: i32) -> String {
    format!("{key} {cutscene}")
}

/// Kind 79's `who` read back: (key, cutscene).
pub fn parse_scene_word(who: &str) -> Option<(u32, i32)> {
    let mut parts = who.split(' ');
    let key = parts.next()?.parse().ok()?;
    let cutscene = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((key, cutscene))
}

/// Kind 79's answer, host -> the asking guest (the same kind; a guest reads only answers, a host only asks): `sent
/// <steam>` (the host's send ran) or `refused <steam>`.
pub fn scene_answer_word(steam: u64, sent: bool) -> String {
    format!("{} {steam}", if sent { "sent" } else { "refused" })
}

/// Kind 79's answer read back: (the guest it answers, sent).
pub fn parse_scene_answer_word(who: &str) -> Option<(u64, bool)> {
    let mut parts = who.split(' ');
    let sent = match parts.next()? {
        "sent" => true,
        "refused" => false,
        _ => return None,
    };
    let steam = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((steam, sent))
}

/// Whether a guest drops a host 0x68 for event 950 (pure): switch on, a guest that asked for its scene in the last
/// [`SECOND_DROP_KEEP`], and its own wait no longer stored (the first 0x68 resumed it; a second one would find 950 not
/// running and play the scene again, or sit queued).
pub fn second_scene_dropped(switch: bool, client: bool, event_id: u32, asked_ago: Option<Duration>, wait_stored: bool) -> bool {
    switch && client && event_id == STORY_EVENT && asked_ago.is_some_and(|d| d <= SECOND_DROP_KEEP) && !wait_stored
}

/// Whether the host sends the 0x66 for a guest's scene it sent (pure): once, at the guest's start word, or
/// [`SCENE_END_FALLBACK`] after the 0x68 when no word came (an early 0x66 only sets the bit the follower's end step
/// reads; research 3 of 2026-12-08/04).
pub fn scene_end_due(started: bool, end_sent: bool, since_sent: Duration) -> bool {
    !end_sent && (started || since_sent >= SCENE_END_FALLBACK)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reads(on: &[u32]) -> impl Fn(u32) -> Option<bool> + '_ {
        move |id| Some(on.contains(&id))
    }

    /// The host's award: the bundle carries the ids that read on there (live: all four at the award), in their order.
    #[test]
    fn the_bundle_carries_the_ids_on_at_the_award() {
        let here = [951, 953, 4680, 4681];
        let b = Bundle { name: "test 7".into(), ids: BUNDLE_IDS.iter().copied().filter(|id| here.contains(id)).collect() };
        assert_eq!(encode(&b), "test 7|951,953,4680,4681");
        let some = Bundle { name: "h".into(), ids: BUNDLE_IDS.iter().copied().filter(|id| [951, 4681].contains(id)).collect() };
        assert_eq!(encode(&some), "h|951,4681");
        assert_eq!(encode(&Bundle { name: "h".into(), ids: vec![] }), "h|");
    }

    /// With the whistle here, only the ids that read off are written; all on: nothing left (complete).
    #[test]
    fn the_receiver_writes_only_ids_that_are_off() {
        let take = receive(Some(false), Some(false), Some(true), false, &BUNDLE_IDS, reads(&[953]));
        assert_eq!(take, Take::Write(vec![951, 4680, 4681]));
        let done = receive(Some(true), Some(false), Some(true), true, &BUNDLE_IDS, reads(&BUNDLE_IDS));
        assert_eq!(done, Take::Write(vec![]));
        // An id that cannot be read waits (retried next frame).
        let unread = receive(Some(false), Some(false), Some(true), false, &BUNDLE_IDS, |id| (id != 4680).then_some(false));
        assert_eq!(unread, Take::WaitWhistle);
    }

    /// A save that has met Melina, has 4681 and the whistle takes nothing.
    #[test]
    fn a_receiver_that_already_accepted_takes_nothing() {
        assert_eq!(receive(Some(true), Some(true), Some(true), false, &BUNDLE_IDS, reads(&BUNDLE_IDS)), Take::AlreadyAccepted);
        // The whistle's flag unreadable: wait (never "accepted" without it).
        assert_eq!(receive(Some(true), Some(true), None, false, &BUNDLE_IDS, |_| None), Take::WaitWhistle);
        // Met but declined at home (owner's decision 1): the accepted state is taken.
        assert_eq!(receive(Some(true), Some(false), Some(false), false, &BUNDLE_IDS, reads(&[951, 953])), Take::NeedWhistle);
    }

    /// Build 22 review: 951 and 4681 on without the whistle (the offer heard and declined, or a quit between 4681 and the
    /// award) is not the accepted state: the whistle is given, then the flags still off are written.
    #[test]
    fn met_and_4681_without_the_whistle_still_takes_the_whistle() {
        let here = reads(&[951, 953, 4681]);
        assert_eq!(receive(Some(true), Some(true), Some(false), false, &BUNDLE_IDS, &here), Take::NeedWhistle);
        assert_eq!(receive(Some(true), Some(true), Some(false), true, &BUNDLE_IDS, &here), Take::WaitWhistle);
        assert_eq!(receive(Some(true), Some(true), Some(true), true, &BUNDLE_IDS, &here), Take::Write(vec![4680]));
    }

    /// No flag before the whistle: first the whistle, then a wait until its flag reads on, then the flags.
    #[test]
    fn no_flags_without_the_whistle_flag() {
        let off = reads(&[]);
        assert_eq!(receive(Some(false), Some(false), Some(false), false, &BUNDLE_IDS, &off), Take::NeedWhistle);
        assert_eq!(receive(Some(false), Some(false), Some(false), true, &BUNDLE_IDS, &off), Take::WaitWhistle);
        assert_eq!(receive(Some(false), Some(false), None, true, &BUNDLE_IDS, &off), Take::WaitWhistle);
        assert_eq!(receive(None, Some(false), Some(true), true, &BUNDLE_IDS, &off), Take::WaitWhistle);
        assert_eq!(receive(Some(false), Some(false), Some(true), true, &BUNDLE_IDS, &off), Take::Write(BUNDLE_IDS.to_vec()));
    }

    /// The text round-trips; another id, a repeat, a bad number or no separator is refused.
    #[test]
    fn the_bundle_text_round_trips_and_rejects_other_ids() {
        let b = Bundle { name: "Tarnished".into(), ids: BUNDLE_IDS.to_vec() };
        assert_eq!(decode(&encode(&b)), Some(b));
        assert_eq!(decode("a|b|951"), Some(Bundle { name: "a|b".into(), ids: vec![951] }), "the last separator splits");
        assert_eq!(decode("h|"), Some(Bundle { name: "h".into(), ids: vec![] }));
        assert_eq!(decode("h|951,9000"), None, "9000 is not a bundle id");
        assert_eq!(decode("h|961"), None, "event 961's own flag is derived state");
        assert_eq!(decode("h|951,951"), None);
        assert_eq!(decode("h|951,x"), None);
        assert_eq!(decode("no separator"), None);
        // A name with a separator is cleaned on the way out, and still reads back.
        assert_eq!(encode(&Bundle { name: "a\tb".into(), ids: vec![4681] }), "a b|4681");
    }

    /// The pending file names its character; a line without one, or with a bad bundle, is refused.
    #[test]
    fn the_pending_file_line_names_its_character() {
        let b = Bundle { name: "host".into(), ids: vec![951, 4681] };
        let line = file_line("guest", &b);
        assert_eq!(line, "guest\thost|951,4681");
        assert_eq!(parse_file_line(&format!("{line}\r\n")), Some(("guest".to_string(), b)));
        assert_eq!(parse_file_line("\thost|951"), None);
        assert_eq!(parse_file_line("guest host|951"), None);
        assert_eq!(parse_file_line("guest\thost|42"), None);
    }

    /// One line per character: a new bundle replaces only its own character's line; taking it out leaves the others.
    #[test]
    fn the_pending_file_keeps_one_line_per_character() {
        let a = Bundle { name: "host".into(), ids: vec![951] };
        let b = Bundle { name: "host".into(), ids: vec![4681] };
        let text = replace_line("", "guest a", Some(&file_line("guest a", &a)));
        let text = replace_line(&text, "guest b", Some(&file_line("guest b", &b)));
        assert_eq!(text, "guest a\thost|951\nguest b\thost|4681\n");
        assert_eq!(line_for(&text, "guest a"), Some(a.clone()));
        assert_eq!(line_for(&text, "guest b"), Some(b.clone()));
        assert_eq!(line_for(&text, "guest c"), None);
        let text = replace_line(&text, "guest a", Some(&file_line("guest a", &b)));
        assert_eq!(text, "guest b\thost|4681\nguest a\thost|4681\n");
        let text = replace_line(&text, "guest a", None);
        assert_eq!(text, "guest b\thost|4681\n");
        assert_eq!(replace_line(&text, "guest b", None), "");
        // A line that does not read is kept; blank lines go.
        assert_eq!(replace_line("junk\n\n", "guest a", None), "junk\n");
    }

    /// The grace conversation ids are never bundle ids (and 961-968, 9001 / 9021, 60100 / 710520 are neither).
    #[test]
    fn the_grace_conversation_ids_are_not_progress() {
        for id in GRACE_TALK_IDS {
            assert!(!BUNDLE_IDS.contains(&id));
        }
        for id in [961, 968, 60_100, 710_520] {
            assert!(!BUNDLE_IDS.contains(&id) && !GRACE_TALK_IDS.contains(&id));
        }
        assert!(GRACE_TALK_IDS.contains(&9001) && GRACE_TALK_IDS.contains(&9021));
        assert_eq!(MET, BUNDLE_IDS[0]);
        assert_eq!(ACCEPTED, BUNDLE_IDS[3]);
    }

    // ---- Owner decision 2 reversed (2026-12-06): a guest-first acceptance reaches the host too ----------------------

    /// A guest's own award sends one bundle (with the switch), never a gift copy; an award this mod made while taking a
    /// bundle or a copy is never shared (no echo); the host's own award shares as before.
    #[test]
    fn a_guest_first_acceptance_is_sent_once_and_never_from_our_own_award() {
        assert_eq!(award_step(MELINA_LOT, Role::Guest, true, true, true, false), AwardStep::GuestKeeps { send: true });
        assert_eq!(
            award_step(MELINA_LOT, Role::Guest, true, true, false, false),
            AwardStep::GuestKeeps { send: false },
            "switch off: build 22 as it was (kept its own, not sent)"
        );
        assert_eq!(award_step(MELINA_LOT, Role::Guest, false, true, true, false), AwardStep::GuestAtHome);
        assert_eq!(award_step(MELINA_LOT, Role::Host, false, true, true, false), AwardStep::HostShares);
        for role in [Role::Host, Role::Guest] {
            assert_eq!(award_step(MELINA_LOT, role, role == Role::Guest, true, true, true), AwardStep::Ignore, "our own award");
        }
        assert_eq!(award_step(MELINA_LOT, Role::Guest, true, false, true, false), AwardStep::Ignore, "melina_share off");
        assert_eq!(award_step(100_010, Role::Guest, true, true, true, false), AwardStep::Ignore, "another lot");
        assert_eq!(award_step(MELINA_LOT, Role::Alone, false, true, true, false), AwardStep::Ignore);
    }

    /// Guest-first review: the three triggers (the award, the award items_both skips, the talk's 4680) send one bundle
    /// per acceptance; only a guest in another's world with both switches sends; an unanswered send to the same host is
    /// sent again at the next link instead.
    #[test]
    fn the_send_triggers_give_one_bundle() {
        assert!(guest_sends(Role::Guest, true, true, true, false, false));
        assert!(!guest_sends(Role::Guest, true, true, true, true, false), "a trigger of the same acceptance a moment ago");
        assert!(!guest_sends(Role::Guest, true, true, true, false, true), "unanswered: the next link sends it again");
        assert!(!guest_sends(Role::Guest, true, true, false, false, false), "melina_share_guest_first off: build 22");
        assert!(!guest_sends(Role::Guest, true, false, true, false, false), "melina_share off");
        assert!(!guest_sends(Role::Guest, false, true, true, false, false), "at home: its own world");
        assert!(!guest_sends(Role::Host, false, true, true, false, false));
        assert!(!guest_sends(Role::Alone, true, true, true, false, false));
    }

    /// Guest-first review: an unanswered send is kept (one line per character, the host by its tag, never its id), sent
    /// again only to the same host, given up after SEND_TRIES_MAX sends, cleared by a bundle from that host only.
    #[test]
    fn an_unanswered_send_is_kept_for_the_same_host() {
        let a = host_tag(76_561_000_000_000_001);
        let b = host_tag(76_561_000_000_000_002);
        assert_ne!(a, b);
        assert_ne!(a, 0);
        assert_eq!(a, host_tag(76_561_000_000_000_001), "the same partner, the same tag every run");
        let o = Outgoing { host: a, bundle: Bundle { name: "guest".into(), ids: BUNDLE_IDS.to_vec() }, tries: 1 };
        let line = out_line("guest", &o);
        assert!(!line.contains("76561"), "the file never holds the id");
        assert_eq!(parse_out_line(&format!("{line}\r\n")), Some(("guest".to_string(), o.clone())));
        assert_eq!(parse_out_line("guest\t0000000000000000\t1\tguest|951"), None, "no tag");
        assert_eq!(parse_out_line("guest\tzz\t1\tguest|951"), None);
        assert_eq!(parse_out_line("\t0000000000000001\t1\tguest|951"), None);
        let text = replace_out_line("other\t0000000000000001\t2\tother|4681\n", "guest", Some(&line));
        assert_eq!(out_for(&text, "guest"), Some(o.clone()));
        assert!(out_for(&text, "other").is_some());
        assert_eq!(replace_out_line(&text, "guest", None), "other\t0000000000000001\t2\tother|4681\n");
        assert_eq!(resend_step(&o, a), Resend::Send);
        assert_eq!(resend_step(&o, b), Resend::Keep, "another host never gets this acceptance");
        assert_eq!(resend_step(&Outgoing { tries: SEND_TRIES_MAX, ..o.clone() }, a), Resend::GiveUp);
        assert!(answers(Some(&o), 76_561_000_000_000_001));
        assert!(!answers(Some(&o), 76_561_000_000_000_002));
        assert!(!answers(None, 76_561_000_000_000_001));
    }

    /// Guest-first review: a pending line keeps its origin; a guest's acceptance taken by the host reads back as one, a
    /// build 22 line as not; an unknown third field never reads; one line per character whatever the origin.
    #[test]
    fn a_pending_line_keeps_its_origin() {
        let b = Bundle { name: "guest".into(), ids: BUNDLE_IDS.to_vec() };
        let line = file_entry("host", &b, true);
        assert_eq!(line, "host\tguest|951,953,4680,4681\tguest");
        assert_eq!(parse_file_entry(&line), Some(("host".to_string(), b.clone(), true)));
        assert_eq!(parse_file_entry(&file_line("host", &b)), Some(("host".to_string(), b.clone(), false)));
        assert_eq!(parse_file_entry("host\tguest|951\tsomething"), None);
        assert_eq!(entry_for(&format!("{line}\n"), "host"), Some((b.clone(), true)));
        assert_eq!(line_for(&format!("{line}\n"), "host"), Some(b.clone()));
        let text = replace_line(&format!("{line}\n"), "host", Some(&file_line("host", &b)));
        assert_eq!(text, "host\tguest|951,953,4680,4681\n", "the marked line was replaced, not kept beside");
    }

    /// Guest-first review: a second bundle for the same character merges (the ids of both, from a guest if either, the
    /// guest's name for the host's message).
    #[test]
    fn a_second_bundle_merges_into_the_pending_one() {
        let own = Bundle { name: "guest".into(), ids: vec![4681, 951] };
        let back = Bundle { name: "host".into(), ids: vec![953, 951] };
        assert_eq!(merge(&own, false, &back, false), (Bundle { name: "guest".into(), ids: vec![951, 953, 4681] }, false));
        let stale = Bundle { name: "old host".into(), ids: vec![951] };
        let theirs = Bundle { name: "guest".into(), ids: BUNDLE_IDS.to_vec() };
        assert_eq!(merge(&stale, false, &theirs, true), (theirs.clone(), true), "the guest's acceptance names the message");
        assert_eq!(merge(&theirs, true, &stale, false), (theirs.clone(), true));
    }

    /// The host takes a guest's bundle only with both switches; a guest takes the host's with `melina_share`.
    #[test]
    fn the_host_takes_a_guests_bundle_only_with_both_switches() {
        assert!(takes_bundle(Role::Host, true, true));
        assert!(!takes_bundle(Role::Host, true, false), "melina_share_guest_first off: ignored as in build 22");
        assert!(!takes_bundle(Role::Host, false, true), "melina_share off");
        assert!(takes_bundle(Role::Guest, true, false));
        assert!(!takes_bundle(Role::Guest, false, true));
        assert!(!takes_bundle(Role::Alone, true, true));
    }

    /// The take waits while this game's own grace conversation reads open (or unread), at most TALK_WAIT_MAX, in its own
    /// world with the switch on only.
    #[test]
    fn the_take_waits_while_the_own_grace_talk_is_open() {
        assert_eq!(talk_open([Some(false), Some(false)]), Some(false));
        assert_eq!(talk_open([Some(false), None]), None);
        assert_eq!(talk_open([None, Some(true)]), Some(true));
        let short = Duration::from_secs(5);
        assert!(talk_holds(true, true, Some(true), short));
        assert!(talk_holds(true, true, None, short), "unread: wait");
        assert!(!talk_holds(true, true, Some(false), short));
        assert!(!talk_holds(true, true, Some(true), TALK_WAIT_MAX), "past the longest wait: taken anyway");
        assert!(!talk_holds(false, true, Some(true), short), "a guest in another's world: build 22's path");
        assert!(!talk_holds(true, false, Some(true), short), "switch off: build 22's path");
    }

    /// Guest-first review: the wait's time starts at the first open read, runs on while it reads open (or unread), starts
    /// again from zero after a closed read, and goes ahead at TALK_WAIT_MAX; nothing is watched in another's world or
    /// with the switch off.
    #[test]
    fn the_talk_wait_counts_from_its_first_open_read() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        assert_eq!(talk_wait(false, true, Some(true), None, t0), (None, TalkWait::NotWatched));
        assert_eq!(talk_wait(true, false, Some(true), Some(t0), at(500)), (None, TalkWait::NotWatched));
        assert_eq!(talk_wait(true, true, Some(false), Some(t0), at(10)), (None, TalkWait::Closed));
        let (since, v) = talk_wait(true, true, Some(true), None, at(10));
        assert_eq!((since, v), (Some(at(10)), TalkWait::Open), "the first open read starts the time");
        assert_eq!(talk_wait(true, true, None, since, at(100)), (Some(at(10)), TalkWait::Open), "unread: still waiting");
        assert_eq!(talk_wait(true, true, Some(true), since, at(189)), (Some(at(10)), TalkWait::Open));
        assert_eq!(talk_wait(true, true, Some(true), since, at(190)), (Some(at(10)), TalkWait::GoAhead));
        // A closed read in between starts it again.
        let (since, _) = talk_wait(true, true, Some(false), since, at(150));
        assert_eq!(talk_wait(true, true, Some(true), since, at(200)), (Some(at(200)), TalkWait::Open));
    }

    /// The own world's talk never gives a second whistle once a bundle's take gave it one (the host, or a former guest's
    /// pending line taken at home).
    #[test]
    fn the_own_worlds_talk_cannot_give_a_second_whistle() {
        assert!(talk_award_is_double(MELINA_LOT, true, true, true, true, Some(true)));
        assert!(!talk_award_is_double(MELINA_LOT, true, true, true, true, Some(false)), "first whistle: given");
        assert!(!talk_award_is_double(MELINA_LOT, true, true, true, true, None), "unread: the game's own award");
        assert!(!talk_award_is_double(MELINA_LOT, true, true, false, true, Some(true)), "switch off: build 22");
        assert!(!talk_award_is_double(MELINA_LOT, true, true, true, false, Some(true)), "not the talk's award");
        assert!(!talk_award_is_double(MELINA_LOT, false, true, true, true, Some(true)), "another's world: items_both's guard");
        assert!(!talk_award_is_double(100_010, true, true, true, true, Some(true)));
    }

    /// Guest-first review: only a guest's acceptance taken by the host, and only a take that gave the acceptance, shows
    /// the host's message (in any role: the session may have ended) and is passed on (while hosting). A bundle this
    /// character got as a guest, or its own acceptance finished at home or while hosting later, does neither, and keeps
    /// its build 22 item notice.
    #[test]
    fn only_a_guests_acceptance_taken_by_the_host_is_shown_and_passed_on() {
        let yes = Finish { host_notice: true, pass_on: true };
        let none = Finish { host_notice: false, pass_on: false };
        assert_eq!(finish(Role::Host, true, true, true, true), yes);
        assert_eq!(finish(Role::Alone, true, true, true, true), Finish { host_notice: true, pass_on: false }, "the guest left");
        assert_eq!(finish(Role::Guest, true, true, true, true), Finish { host_notice: true, pass_on: false });
        assert_eq!(finish(Role::Host, true, true, false, true), none, "a stale line from its time as a guest");
        assert_eq!(finish(Role::Alone, true, true, false, true), none, "a guest's line finished at home");
        assert_eq!(finish(Role::Host, true, true, true, false), none, "already accepted: nothing");
        assert_eq!(finish(Role::Host, true, false, true, true), none, "switch off");
        assert!(whistle_item_notice(true, false), "a guest's notice as in build 22, at home too");
        assert!(!whistle_item_notice(true, true));
        assert!(whistle_item_notice(false, true));
        assert!(gives_acceptance(true, &[]));
        assert!(gives_acceptance(false, &[951, 953]));
        assert!(gives_acceptance(false, &[4681]));
        assert!(!gives_acceptance(false, &[4680]), "completing an acceptance already there");
        assert!(!gives_acceptance(false, &[]));
    }

    /// Guest-first review: 951, 4681 and the whistle with 4680 still off is not "already accepted": 4680 is written.
    #[test]
    fn already_accepted_needs_every_listed_id() {
        let here = reads(&[951, 953, 4681]);
        assert_eq!(receive(Some(true), Some(true), Some(true), false, &BUNDLE_IDS, &here), Take::Write(vec![4680]));
        assert_eq!(receive(Some(true), Some(true), Some(true), false, &BUNDLE_IDS, |id| (id != 4680).then_some(true)), Take::WaitWhistle);
        assert_eq!(receive(Some(true), Some(true), Some(true), false, &[951, 4681], &here), Take::AlreadyAccepted);
    }

    // A small model of two or three games running the rules above: each game's own save (world view and own save as one
    // set), the whistles it holds, its pending bundle and its origin, its unanswered send, its outbox, its clock. A
    // guest's world-view writes and its home writes are one set here; the cdylib checks both.

    const HOST: u64 = 1;
    const GUEST: u64 = 2;
    const OTHER: u64 = 3;

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Msg {
        Bundle(Bundle),
        Gift,
    }

    struct Game {
        name: &'static str,
        id: u64,
        save: Vec<u32>,
        whistles: u32,
        pending: Option<(Bundle, bool)>,
        given: bool,
        took: bool,
        bundle_taken: bool,
        talk_open: bool,
        talk_since: Option<Instant>,
        now: Instant,
        recent_send: bool,
        out: Option<Outgoing>,
        notices: u32,
        outbox: Vec<Msg>,
    }

    impl Game {
        fn new(name: &'static str, id: u64, save: &[u32]) -> Self {
            Game {
                name,
                id,
                save: save.to_vec(),
                whistles: 0,
                pending: None,
                given: false,
                took: false,
                bundle_taken: false,
                talk_open: false,
                talk_since: None,
                now: Instant::now(),
                recent_send: false,
                out: None,
                notices: 0,
                outbox: Vec::new(),
            }
        }
        fn on(&self, id: u32) -> bool {
            self.save.contains(&id)
        }
        fn set(&mut self, id: u32) {
            if !self.on(id) {
                self.save.push(id);
            }
        }
        fn ids_on(&self) -> Vec<u32> {
            BUNDLE_IDS.iter().copied().filter(|id| self.on(*id)).collect()
        }
        /// An award of the lot (the game's or ours): one whistle, its flag.
        fn award(&mut self) {
            self.whistles += 1;
            self.set(WHISTLE_FLAG);
        }
        /// A trigger of this guest's own acceptance (the award, the skipped award, the talk's 4680).
        fn guest_trigger(&mut self) {
            let b = Bundle { name: self.name.into(), ids: BUNDLE_IDS.to_vec() };
            if guest_sends(Role::Guest, true, true, true, self.recent_send, self.out.is_some()) {
                self.outbox.push(Msg::Bundle(b.clone()));
                self.recent_send = true;
                self.out = Some(Outgoing { host: host_tag(HOST), bundle: b.clone(), tries: 1 });
            }
            self.keep(b, false);
        }
        /// This game's own grace talk accepts the offer (4681, then 4680 and the award in one frame).
        fn talk_accepts(&mut self, role: Role, away: bool) {
            self.set(MET);
            self.set(953);
            self.set(ACCEPTED);
            let whistle = Some(self.on(WHISTLE_FLAG));
            // The own world's guard (this design): the talk's award skipped, nothing sent.
            if talk_award_is_double(MELINA_LOT, !away, true, true, true, whistle) {
                self.set(4680);
                return;
            }
            self.set(4680);
            // A guest in another's world whose own save has the whistle: items_both skips the award; the skip and the
            // talk's 4680 are the triggers.
            if role == Role::Guest && away && whistle == Some(true) {
                self.guest_trigger();
                self.guest_trigger();
                return;
            }
            self.award();
            match award_step(MELINA_LOT, role, away, true, true, false) {
                AwardStep::HostShares => {
                    self.outbox.push(Msg::Bundle(Bundle { name: self.name.into(), ids: self.ids_on() }));
                    self.outbox.push(Msg::Gift);
                }
                AwardStep::GuestKeeps { send } => {
                    assert!(send);
                    // The talk's 4680 and the award: two triggers, one bundle.
                    self.guest_trigger();
                    self.guest_trigger();
                }
                other => panic!("{other:?}"),
            }
        }
        fn keep(&mut self, b: Bundle, from_guest: bool) {
            self.pending = Some(match self.pending.take() {
                Some((old, old_guest)) => merge(&old, old_guest, &b, from_guest),
                None => {
                    self.given = false;
                    self.took = false;
                    (b, from_guest)
                }
            });
        }
        fn receive_msg(&mut self, role: Role, from: u64, m: Msg) {
            match m {
                Msg::Bundle(b) => {
                    if takes_bundle(role, true, true) {
                        if role == Role::Guest {
                            self.bundle_taken = true;
                            if answers(self.out.as_ref(), from) {
                                self.out = None;
                            }
                        }
                        self.keep(b, role == Role::Host);
                    }
                }
                // The gift arm: skipped after a taken bundle from the same sender, or with the lot's flag on here.
                Msg::Gift => {
                    if !(self.bundle_taken || self.on(WHISTLE_FLAG)) {
                        self.award();
                    }
                }
            }
        }
        /// Run the pending bundle's steps until it is done or waits for the talk (the cdylib: one step per ready frame).
        fn step(&mut self, role: Role) {
            for _ in 0..8 {
                let Some((b, from_guest)) = self.pending.clone() else { return };
                let (since, wait) = talk_wait(role != Role::Guest, true, Some(self.talk_open), self.talk_since, self.now);
                self.talk_since = since;
                if wait == TalkWait::Open {
                    return;
                }
                let own = |id: u32| Some(self.on(id));
                match receive(own(MET), own(ACCEPTED), own(WHISTLE_FLAG), self.given, &b.ids, own) {
                    Take::AlreadyAccepted => self.pending = None,
                    Take::NeedWhistle => {
                        // Our own award: never shared again (no echo).
                        assert_eq!(award_step(MELINA_LOT, role, role == Role::Guest, true, true, true), AwardStep::Ignore);
                        self.award();
                        self.given = true;
                        self.took = true;
                    }
                    Take::WaitWhistle => panic!("{}: the model reads every flag", self.name),
                    Take::Write(ids) => {
                        self.took |= gives_acceptance(false, &ids);
                        for id in ids {
                            self.set(id);
                        }
                        self.pending = None;
                        let f = finish(role, true, true, from_guest, self.took);
                        if f.host_notice {
                            self.notices += 1;
                        }
                        if f.pass_on {
                            self.outbox.push(Msg::Bundle(Bundle { name: self.name.into(), ids: self.ids_on() }));
                            self.outbox.push(Msg::Gift);
                        }
                    }
                }
            }
        }
        fn accepted(&self) -> bool {
            BUNDLE_IDS.iter().all(|id| self.on(*id)) && self.on(WHISTLE_FLAG) && self.whistles == 1
        }
    }

    /// Deliver `from`'s outbox to each of `to` (the host's messages reach every guest; a guest's reach the host only).
    fn deliver(from: &mut Game, to: &mut [(&mut Game, Role)]) {
        let out = std::mem::take(&mut from.outbox);
        for (game, role) in to.iter_mut() {
            for m in &out {
                game.receive_msg(*role, from.id, m.clone());
            }
        }
    }

    /// The owner's rule: the guest accepts first in the host's world; the host (never met Melina) gets the whole
    /// accepted state once, shows its message once, passes it on once, the accepting guest skips both the bundle and the
    /// gift copy that come back (and its send is answered), another guest takes it once, and nothing echoes.
    #[test]
    fn a_guest_first_acceptance_reaches_the_host_and_the_other_guests_once() {
        let mut host = Game::new("host", HOST, &[]);
        let mut guest = Game::new("guest", GUEST, &[]);
        let mut other = Game::new("other", OTHER, &[]);
        guest.talk_accepts(Role::Guest, true);
        guest.step(Role::Guest);
        assert_eq!(guest.outbox.len(), 1, "one bundle to the host (two triggers), no gift copy");
        assert!(guest.accepted());
        assert!(guest.out.is_some(), "kept until the host answers");
        deliver(&mut guest, &mut [(&mut host, Role::Host)]);
        host.step(Role::Host);
        assert!(host.accepted(), "the host's save has the whole state and one whistle");
        assert_eq!(host.notices, 1, "the host's message once");
        assert_eq!(host.outbox.len(), 2, "passed on once: the bundle and the gift copy");
        deliver(&mut host, &mut [(&mut guest, Role::Guest), (&mut other, Role::Guest)]);
        guest.step(Role::Guest);
        other.step(Role::Guest);
        assert!(guest.accepted(), "the accepting guest skipped both");
        assert!(guest.out.is_none(), "the host's pass-on answered the send");
        assert!(other.accepted(), "another guest took it once");
        assert_eq!(guest.notices + other.notices, 0, "a guest never shows the host's message");
        assert!(guest.outbox.is_empty() && other.outbox.is_empty(), "a guest's take sends nothing (no echo)");
        // A second step changes nothing anywhere.
        host.step(Role::Host);
        assert!(host.outbox.is_empty() && host.pending.is_none());
    }

    /// Guest-first review: the guest's own save already has the whistle (from another host's session), so the talk's
    /// award is skipped by items_both in the new host's world; the skip and the talk's 4680 still send one bundle, and
    /// the host (never met Melina) ends accepted with one whistle.
    #[test]
    fn a_guest_who_already_has_the_whistle_still_accepts_for_the_host() {
        let mut host = Game::new("host", HOST, &[]);
        let mut guest = Game::new("guest", GUEST, &[951, 953, 4680, 4681]);
        guest.award();
        guest.talk_accepts(Role::Guest, true);
        assert_eq!(guest.outbox.len(), 1, "one bundle from the skipped award and the 4680");
        guest.step(Role::Guest);
        assert!(guest.accepted(), "still one whistle on the guest");
        deliver(&mut guest, &mut [(&mut host, Role::Host)]);
        host.step(Role::Host);
        assert!(host.accepted());
        assert_eq!(host.outbox.len(), 2);
    }

    /// A host that declined (951, 953, 4681 on, no whistle) or met Melina only gets the whole accepted state anyway.
    #[test]
    fn a_host_that_declined_takes_the_whole_state() {
        let mut host = Game::new("host", HOST, &[951, 953, 4681]);
        let mut guest = Game::new("guest", GUEST, &[]);
        guest.talk_accepts(Role::Guest, true);
        deliver(&mut guest, &mut [(&mut host, Role::Host)]);
        host.step(Role::Host);
        assert!(host.accepted());
        assert_eq!(host.outbox.len(), 2);
    }

    /// Both accept at about the same time and the bundles cross: one whistle each, nothing passed on, no message, no
    /// loop; the host's own bundle answers the guest's send.
    #[test]
    fn crossing_acceptances_give_one_whistle_each() {
        let mut host = Game::new("host", HOST, &[]);
        let mut guest = Game::new("guest", GUEST, &[]);
        host.talk_accepts(Role::Host, false);
        guest.talk_accepts(Role::Guest, true);
        deliver(&mut host, &mut [(&mut guest, Role::Guest)]);
        deliver(&mut guest, &mut [(&mut host, Role::Host)]);
        host.step(Role::Host);
        guest.step(Role::Guest);
        assert!(host.accepted() && guest.accepted());
        assert_eq!(host.notices, 0);
        assert!(guest.out.is_none());
        assert!(host.outbox.is_empty() && guest.outbox.is_empty(), "the host's take found it already here: nothing passed on");
    }

    /// The guest's bundle reaches the host while its own grace talk runs Melina's offer: the take waits; the host's own
    /// acceptance then shares as usual (the guest skips it) and the take finds the acceptance already there.
    #[test]
    fn a_bundle_arriving_during_the_hosts_own_offer_waits_for_it() {
        let mut host = Game::new("host", HOST, &[951, 953]);
        let mut guest = Game::new("guest", GUEST, &[]);
        guest.talk_accepts(Role::Guest, true);
        host.talk_open = true;
        deliver(&mut guest, &mut [(&mut host, Role::Host)]);
        host.step(Role::Host);
        assert_eq!(host.whistles, 0, "nothing taken while the talk is open");
        host.talk_accepts(Role::Host, false);
        host.talk_open = false;
        host.step(Role::Host);
        assert!(host.accepted());
        assert_eq!(host.notices, 0, "its own acceptance: no message from the guest's");
        assert_eq!(host.outbox.len(), 2, "the host's own acceptance: its bundle and gift copy, nothing more");
        deliver(&mut host, &mut [(&mut guest, Role::Guest)]);
        guest.step(Role::Guest);
        assert!(guest.accepted(), "one whistle on the guest");
    }

    /// Guest-first review: the talk stays open past the longest wait; the take goes ahead with it still open, and the
    /// talk's award that follows is skipped (one whistle).
    #[test]
    fn past_the_longest_wait_the_take_goes_ahead_and_the_talk_gives_no_second_whistle() {
        let mut host = Game::new("host", HOST, &[951, 953]);
        host.keep(Bundle { name: "guest".into(), ids: BUNDLE_IDS.to_vec() }, true);
        host.talk_open = true;
        let t0 = host.now;
        host.step(Role::Host);
        assert_eq!(host.whistles, 0);
        host.now = t0 + TALK_WAIT_MAX - Duration::from_secs(1);
        host.step(Role::Host);
        assert_eq!(host.whistles, 0, "still within the wait");
        host.now = t0 + TALK_WAIT_MAX;
        host.step(Role::Host);
        assert!(host.talk_open, "taken with the talk still open");
        assert!(host.accepted());
        host.talk_accepts(Role::Host, false);
        assert!(host.accepted(), "the talk's award after the take is skipped: still one whistle");
        assert_eq!(host.notices, 1);
    }

    /// Guest-first review: a guest's own acceptance, or a host's bundle it got as a guest, finished at home (alone, or as
    /// the host of a later session) shows no host message and is never passed on.
    #[test]
    fn a_guests_line_finished_at_home_is_neither_shown_nor_passed_on() {
        for role in [Role::Alone, Role::Host] {
            let mut g = Game::new("guest", GUEST, &[]);
            g.keep(Bundle { name: "host".into(), ids: BUNDLE_IDS.to_vec() }, false);
            g.step(role);
            assert!(g.accepted());
            assert_eq!(g.notices, 0, "{role:?}");
            assert!(g.outbox.is_empty(), "{role:?}");
        }
    }

    /// Guest-first review: the host's pass-on reaches the accepting guest while its own take still waits on 4680 (a
    /// home write that did not read back): the pass-on merges, and 4680 is still written (not dropped by "already
    /// accepted").
    #[test]
    fn a_pass_on_reaching_an_unfinished_take_still_writes_the_rest() {
        let mut guest = Game::new("guest", GUEST, &[951, 953, 4681]);
        guest.award();
        guest.keep(Bundle { name: "guest".into(), ids: BUNDLE_IDS.to_vec() }, false);
        guest.receive_msg(Role::Guest, HOST, Msg::Bundle(Bundle { name: "host".into(), ids: BUNDLE_IDS.to_vec() }));
        guest.receive_msg(Role::Guest, HOST, Msg::Gift);
        guest.step(Role::Guest);
        assert!(guest.accepted(), "4680 written, one whistle");
        assert!(guest.pending.is_none());
    }

    /// Spec 2026-12-09b/11 decision 2 (B): on a client load common event 0 starts only 950 (slot 0); every other init
    /// of event 0 is skipped, and nothing is skipped in a load where the guard was not answered.
    #[test]
    fn only_950_starts_from_event_0_on_a_client() {
        let after = Some(156);
        assert!(!story_init_skip(COMMON_EVENT, u32::MAX, after, 0, 950, true), "950 starts");
        assert!(story_init_skip(COMMON_EVENT, u32::MAX, after, 0, 970, true), "a post-guard init is skipped");
        assert!(story_init_skip(COMMON_EVENT, u32::MAX, Some(GUARD_END_INDEX + 1), 0, 970, true), "the first after the guard");
        assert!(story_init_skip(COMMON_EVENT, u32::MAX, after, 1, 950, true), "another slot of 950 is not its init");
        assert!(!story_init_skip(1, u32::MAX, after, 0, 970, true), "another event's 2000 runs");
        assert!(!story_init_skip(COMMON_EVENT, 0x0A00_0000, after, 0, 970, true), "a map block's event 0 runs");
        assert!(!story_init_skip(COMMON_EVENT, u32::MAX, after, 0, 970, false), "B not answered in this load");
    }

    /// Spec 2026-12-09b/11 (PORT item 180 review): the inits before common event 0's guard (indices 0-59: 900, 910,
    /// 1400-1403, 1600, 3040, which vanilla starts on clients) are never skipped, nor the guard's own instructions, nor
    /// an instruction whose position could not be read.
    #[test]
    fn a_pre_guard_init_is_never_skipped() {
        for index in 0..=GUARD_END_INDEX {
            assert!(!story_init_skip(COMMON_EVENT, u32::MAX, Some(index), 0, 900, true), "index {index}");
        }
        assert!(!story_init_skip(COMMON_EVENT, u32::MAX, None, 0, 970, true), "position unread");
    }

    /// Spec 2026-12-09b/11: an own-world load (the game answers the guard 0), the host, another event or operand, and
    /// switch 209 off stay vanilla.
    #[test]
    fn own_world_loads_are_vanilla() {
        assert!(client_load_answer(true, true, Some(false), 0, u32::MAX, 1, true));
        assert!(!client_load_answer(true, true, Some(false), 0, u32::MAX, 1, false), "own world: the game continues");
        assert!(!client_load_answer(true, false, Some(false), 0, u32::MAX, 1, true), "the host");
        assert!(!client_load_answer(false, true, Some(false), 0, u32::MAX, 1, true), "switch off");
        assert!(!client_load_answer(true, true, Some(false), 0, 0x0A00_0000, 1, true), "a map block's copy");
        assert!(!client_load_answer(true, true, Some(false), 0, u32::MAX, 0, true), "another operand");
        assert!(!client_load_answer(true, true, Some(false), 920, u32::MAX, 1, true), "another event");
        assert!(!story_init_skip(COMMON_EVENT, u32::MAX, Some(156), 0, 970, false));
    }

    /// Spec 2026-12-09b/11 decision 5: a guest whose own 951 is on (or unread) neither asks the host nor answers the
    /// client load's guard.
    #[test]
    fn met_951_on_never_arms() {
        assert!(rest_story_asks(true, true, Some(false), 0.88));
        assert!(!rest_story_asks(true, true, Some(true), 0.88));
        assert!(!rest_story_asks(true, true, None, 0.88));
        assert!(!rest_story_asks(true, true, Some(false), 2.5), "out of the grace's reach");
        assert!(!rest_story_asks(true, false, Some(false), 0.5), "the host rests by itself");
        assert!(!client_load_answer(true, true, Some(true), 0, u32::MAX, 1, true));
        assert!(!client_load_answer(true, true, None, 0, u32::MAX, 1, true));
    }

    /// Spec 2026-12-09b/11 decision 1 (A): a ready answer holds 950's "is my world" at 1 until the followed reset + 3 s
    /// (20 s with no reset); the host's answer and both words round-trip.
    #[test]
    fn ready_answers_950s_my_world_until_the_reset() {
        assert!(held_rest_verdict(Duration::from_millis(400), None));
        assert!(held_rest_verdict(Duration::from_secs(19), None));
        assert!(!held_rest_verdict(Duration::from_secs(21), None));
        assert!(held_rest_verdict(Duration::from_secs(5), Some(Duration::from_millis(2900))));
        assert!(!held_rest_verdict(Duration::from_secs(5), Some(Duration::from_millis(3100))));
        let fine = HostView { alive: true, ..HostView::default() };
        assert_eq!(rest_story_answer(fine), RestAnswer::Ready);
        assert_eq!(rest_story_answer(HostView { fight: true, ..fine }), RestAnswer::Busy(RestBusy::Fight));
        assert_eq!(rest_story_answer(HostView { alive: false, ..fine }), RestAnswer::Busy(RestBusy::Dead));
        assert_eq!(rest_story_answer(HostView { loading: true, alive: false, ..fine }), RestAnswer::Busy(RestBusy::Loading));
        assert_eq!(rest_story_answer(HostView { scene: true, ..fine }), RestAnswer::Busy(RestBusy::Scene));
        for a in [RestAnswer::Ready, RestAnswer::Busy(RestBusy::Scene), RestAnswer::Busy(RestBusy::Dead)] {
            assert_eq!(parse_answer_word(&answer_word(42, a)), Some((42, a)));
        }
        assert_eq!(parse_answer_word("busy 42 nap"), None);
        assert_eq!(parse_answer_word("ready 42 x"), None);
        assert_eq!(parse_rest_word(&rest_word(0.876)), Some(0.88));
        assert_eq!(parse_rest_word("x"), None);
        assert!(scene_safety_due(Some(Duration::from_secs(8)), false));
        assert!(!scene_safety_due(Some(Duration::from_secs(8)), true));
        assert!(!scene_safety_due(Some(Duration::from_secs(7)), false));
        assert!(!scene_safety_due(None, false));
    }

    /// Spec 2026-12-11/04 (switch 241): the guest's own 950 asks once per ready answer, only with its wait stored.
    #[test]
    fn the_guest_asks_for_its_scene_once_with_its_wait_stored() {
        assert!(scene_ask_due(true, true, STORY_EVENT, true, false, true));
        assert!(!scene_ask_due(false, true, STORY_EVENT, true, false, true), "switch off: build 27");
        assert!(!scene_ask_due(true, false, STORY_EVENT, true, false, true), "the host plays its own");
        assert!(!scene_ask_due(true, true, 10_002_810, true, false, true), "another event");
        assert!(!scene_ask_due(true, true, STORY_EVENT, false, false, true), "no ready answer");
        assert!(!scene_ask_due(true, true, STORY_EVENT, true, true, true), "asked already for this answer");
        assert!(!scene_ask_due(true, true, STORY_EVENT, true, false, false), "no wait stored");
        assert_eq!(parse_scene_word(&scene_word(0x3b6, 60_420_005)), Some((0x3b6, 60_420_005)));
        assert_eq!(scene_word(0x3b6, 60_420_005), "950 60420005");
        assert_eq!(parse_scene_word("950"), None);
        assert_eq!(parse_scene_word("950 60420005 1"), None);
        assert_eq!(parse_scene_word("x 60420005"), None);
        // The host's answer and the guest's ask never read as each other.
        assert_eq!(parse_scene_answer_word(&scene_answer_word(42, true)), Some((42, true)));
        assert_eq!(parse_scene_answer_word(&scene_answer_word(42, false)), Some((42, false)));
        assert_eq!(parse_scene_answer_word(&scene_word(950, 60_420_005)), None);
        assert_eq!(parse_scene_word(&scene_answer_word(42, true)), None);
        assert_eq!(parse_scene_answer_word("sent 42 x"), None);
    }

    /// Spec 2026-12-11/04: the host sends only for a fresh, unused ready answer, never over its own scene or 950, and
    /// only with that guest alone (the 0x68 goes to every member).
    #[test]
    fn the_host_sends_the_scene_only_for_its_ready_guest() {
        let ok = SceneAsk {
            switch: true,
            host: true,
            event: STORY_EVENT,
            cutscene: 60_420_005,
            ready_age: Some(Duration::from_millis(700)),
            host_scene_busy: false,
            own_story_ago: None,
            only_guest: true,
        };
        assert_eq!(scene_send(ok), Ok(()));
        assert!(scene_send_ok(ok));
        assert_eq!(scene_send(SceneAsk { switch: false, ..ok }), Err(SceneRefuse::Off));
        assert_eq!(scene_send(SceneAsk { host: false, ..ok }), Err(SceneRefuse::NotHost));
        assert_eq!(scene_send(SceneAsk { event: 951, ..ok }), Err(SceneRefuse::NotStory));
        assert_eq!(scene_send(SceneAsk { cutscene: 10_000_010, ..ok }), Err(SceneRefuse::NotStory));
        assert_eq!(scene_send(SceneAsk { ready_age: None, ..ok }), Err(SceneRefuse::NoReady));
        assert_eq!(scene_send(SceneAsk { ready_age: Some(Duration::from_secs(61)), ..ok }), Err(SceneRefuse::NoReady));
        assert!(scene_send_ok(SceneAsk { ready_age: Some(Duration::from_secs(60)), ..ok }));
        assert_eq!(scene_send(SceneAsk { host_scene_busy: true, ..ok }), Err(SceneRefuse::Scene));
        assert_eq!(scene_send(SceneAsk { own_story_ago: Some(Duration::from_secs(5)), ..ok }), Err(SceneRefuse::Own950));
        assert!(scene_send_ok(SceneAsk { own_story_ago: Some(Duration::from_secs(61)), ..ok }));
        assert_eq!(scene_send(SceneAsk { only_guest: false, ..ok }), Err(SceneRefuse::MoreGuests));
        assert!(STORY_CUTSCENES.contains(&60_420_000) && STORY_CUTSCENES.contains(&60_420_007));
    }

    /// Spec 2026-12-11/04: a second 0x68 for 950 after the guest's own wait was used is dropped; the first (the wait
    /// still stored) never is; the host's 0x66 goes once, at the start word or 5 s after the 0x68.
    #[test]
    fn a_second_scene_message_is_dropped_and_the_end_word_goes_once() {
        let asked = Some(Duration::from_secs(2));
        assert!(!second_scene_dropped(true, true, STORY_EVENT, asked, true), "the first resumes the stored wait");
        assert!(second_scene_dropped(true, true, STORY_EVENT, asked, false));
        assert!(!second_scene_dropped(false, true, STORY_EVENT, asked, false), "switch off: build 27");
        assert!(!second_scene_dropped(true, false, STORY_EVENT, asked, false));
        assert!(!second_scene_dropped(true, true, 10_002_810, asked, false));
        assert!(!second_scene_dropped(true, true, STORY_EVENT, None, false), "this guest never asked");
        assert!(!second_scene_dropped(true, true, STORY_EVENT, Some(Duration::from_secs(61)), false));
        assert!(scene_end_due(true, false, Duration::from_millis(600)));
        assert!(!scene_end_due(true, true, Duration::from_millis(600)));
        assert!(!scene_end_due(false, false, Duration::from_millis(4900)));
        assert!(scene_end_due(false, false, Duration::from_secs(5)));
    }
}
