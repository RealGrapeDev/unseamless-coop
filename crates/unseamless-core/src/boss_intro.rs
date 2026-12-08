//! A boss intro belongs to whoever walks in (docs/plans/2026-12-08/04-boss-intro-by-the-walker.md, PORT item 146): the
//! walker controls and skips it, a near partner watches it, a far partner gets nothing and is never pulled in (owner
//! rule R1, both ways). The pure decisions of `unseamless-coop`'s `boss_intro.rs`; the nearby rule itself is
//! [`crate::nearby`].
//!
//! Research before code (PORT item 146) stopped decision 7's far fight (the walker guest's game running the boss): a
//! guest's bank-2002 handler always waits for the host's 0x68 and the 1003 world test that picks the warp branch runs
//! before any 2002, so a block grant asked at the intro comes too late, and whether a guest owner runs the boss's AI, bar
//! and defeat script cannot be shown read-only. Its switch `far_boss_on_guest` is reserved; the fallback ships: decision
//! 4's host-far hold for a block loaded on the host ([`host_far_plan`] `Hold`), the refusal for a block not loaded there
//! ([`refuse_walk`]). The far-fight functions stay here, tested, for the build that proves research 11.

use std::time::Duration;

use crate::combat::caps;
use crate::nearby;

/// A recorded walker counts this long (decision 1: until the event's next wait or 10 s).
pub const WALKER_KEEP: Duration = Duration::from_secs(10);
/// The host-far hold ends when no scene phase started within this long (decision 4).
pub const PHASE_WAIT: Duration = Duration::from_secs(5);
/// The host-far hold's limit (decision 4).
pub const HOLD_MAX: Duration = Duration::from_secs(180);
/// A guest walker waits this long for the host's notice before it counts the host as far (decision 7).
pub const NOTICE_WAIT: Duration = Duration::from_millis(500);
/// The far fight's grant is waited for this long (decision 7).
pub const GRANT_WAIT: Duration = Duration::from_secs(2);
/// A granted block not loaded on the walker this long ends the far fight as a leave (decision 7).
pub const GRANT_UNLOADED: Duration = Duration::from_secs(5);
/// A walker guest's skip with no "skipping" state (0x2a3) within this long sets its own skip bit (decision 6).
pub const SKIP_ACK: Duration = Duration::from_millis(500);
/// The host's prompt comes back when the walker's skip word is not answered this long (decision 6).
pub const PROMPT_BACK: Duration = Duration::from_secs(2);
/// The cutscene manager's state with the skip running (+0x14C, decision 6's fallback check).
pub const SKIP_STATE: u32 = 0x2a3;
/// The cutscene manager's skip bit (+0x14C).
pub const SKIP_BIT: u32 = 0x200;

/// Who walked into a boss intro (decision 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Walker {
    /// The host itself (its own body made the vanilla verdict true, or no other start was recorded).
    Host,
    /// A guest whose body started the boss (`boss_start`'s record), by Steam id.
    Peer(u64),
}

/// The walker of an intro on the host (decision 1): the host when its own body made the vanilla verdict true and no
/// peer was recorded before that frame (`same_frame`: the record is of the same frame as the host's own verdict);
/// otherwise the recorded peer; with neither, the host (the game's own intro, as build 24).
pub fn walker(host_body: bool, recorded_peer: Option<u64>, same_frame: bool) -> Walker {
    match recorded_peer {
        Some(peer) if !(host_body && same_frame) => Walker::Peer(peer),
        _ => Walker::Host,
    }
}

/// What a guest does with the host's 0x68 (decision 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer68 {
    /// The game's own read: the scene queues or plays.
    Vanilla,
    /// The read answers 0: the game never queues or plays it.
    Drop,
}

/// A guest's answer to the host's 0x68 (decision 3): only a known boss start of the host (`BOSS_STARTS`) is judged; it
/// is dropped when its event does not run here (its block is not loaded here: far) or this player is far from the
/// walker; else vanilla.
pub fn on_0x68(known_start: bool, near: bool, running: bool) -> Answer68 {
    if known_start && (!running || !near) { Answer68::Drop } else { Answer68::Vanilla }
}

/// Whether a guest's own bank-2002 step returns 1 with no wait (decision 3): its 0x68 was dropped here or its scene was
/// already played (an orphan wait would block the single wait slot).
pub fn orphan_guard(dropped_or_played: bool) -> bool {
    dropped_or_played
}

/// Whose prompt check is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Host,
    Guest,
}

/// The skip prompt's answer (decision 6): `Some(answer)` replaces the game's, `None` keeps it. On the walker guest
/// (`controller_here`: a notice names this guest controller for the playing id) the prompt shows when the only failing
/// term was the follower test; on the host (`controller_here`: a guest controls the current id) it is withheld.
pub fn prompt(role: Role, controller_here: bool, only_follower_failed: bool) -> Option<bool> {
    match role {
        Role::Guest if controller_here && only_follower_failed => Some(true),
        Role::Host if controller_here => Some(false),
        _ => None,
    }
}

/// Why the host-far hold let go (decision 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseWhy {
    /// The walker's scene ended (its `SCENE_PHASE` ended).
    SceneEnded,
    /// The walker died, left or unloaded.
    WalkerGone,
    /// No `SCENE_PHASE` started within [`PHASE_WAIT`].
    NoScene,
    /// [`HOLD_MAX`] ran out.
    TimeLimit,
}

impl ReleaseWhy {
    pub fn text(self) -> &'static str {
        match self {
            ReleaseWhy::SceneEnded => "the walker's scene ended",
            ReleaseWhy::WalkerGone => "the walker died, left or unloaded",
            ReleaseWhy::NoScene => "no scene started on the walker's game within 5 s",
            ReleaseWhy::TimeLimit => "the hold's 180 s ran out",
        }
    }
}

/// Whether the host-far hold lets go now (decision 4): the walker's scene ended, the walker gone, no scene phase started
/// within [`PHASE_WAIT`] of the host's own 0x68 send (`since_sent`; review fix: counted from the send, not from the
/// hold's first frame, and a scene that has started is never "no scene"), or [`HOLD_MAX`].
pub fn release(ended: bool, started: bool, walker_gone: bool, since_sent: Option<Duration>, held_for: Duration) -> Option<ReleaseWhy> {
    if ended {
        Some(ReleaseWhy::SceneEnded)
    } else if walker_gone {
        Some(ReleaseWhy::WalkerGone)
    } else if !started && since_sent.is_some_and(|d| d >= PHASE_WAIT) {
        Some(ReleaseWhy::NoScene)
    } else if held_for >= HOLD_MAX {
        Some(ReleaseWhy::TimeLimit)
    } else {
        None
    }
}

/// Whether the host-far hold sends its 0x66 {id} now, before the release (review fix): once the walker's scene has
/// started, once. In vanilla the master's 0x66 frees a follower's end step (research 3: it sets scene +0xBC bit 0x40,
/// read only by the end step, so an early one never cuts the scene short); the far host does not play the scene, so
/// without it the walker's end would wait for the release and the release for the walker's end.
pub fn end_early(started: bool, already_sent: bool) -> bool {
    started && !already_sent
}

/// How near the boss character the host's own body must come for the far fight to count as entered (decision 8).
pub const ENTER_M: f32 = nearby::NEAR_M;

/// Whether the host has entered a fight it was judged far from (decision 8, review fix): its own block in the fight's
/// chunk and its body within [`ENTER_M`] of the boss character (one physics frame on one game). Kept once true.
pub fn entered_by(own_in_chunk: bool, dist_to_boss: Option<f32>) -> bool {
    own_in_chunk && dist_to_boss.is_some_and(|d| d <= ENTER_M)
}

/// Whose position a guest judges the host's 0x68 against (decision 2's anchor; review fix).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor68 {
    /// This guest walked in (its own region test, or the host's notice names it): never dropped.
    Mine,
    /// Another guest walked in (the host's notice names it): that guest's copy.
    Walker(u64),
    /// No walker known here: the host's copy.
    Host(u64),
}

/// The anchor for a host's 0x68 on a guest: `own_walk` this guest's own body made the start's region test true this
/// load; `notice_walker` the walker a fresh notice for this event names (0 = the host).
pub fn anchor_for_0x68(own_walk: bool, notice_walker: Option<u64>, me: Option<u64>, host: u64) -> Anchor68 {
    match notice_walker {
        _ if own_walk => Anchor68::Mine,
        Some(w) if me.is_some_and(|m| m == w) => Anchor68::Mine,
        Some(w) if w != 0 => Anchor68::Walker(w),
        _ => Anchor68::Host(host),
    }
}

/// Whether a dropped 0x68's record is kept (review fix): for the whole load it was dropped in, whatever its age, so a
/// guest that reaches its own 2002 for that event much later never stores an orphan wait.
pub fn keep_drop(dropped_in_load: u32, load: u32) -> bool {
    dropped_in_load == load
}

/// The longest a follow of the host's move is held for this game's own fight (decision 11's safety cap).
pub const OFFER_HOLD_MAX: Duration = Duration::from_secs(20 * 60);

/// The distance start (decision 5): on the session host, a recognised boss start, an inside test with 10000 as one
/// entity, a vanilla false, a living guest copy within the radius of the other entity.
pub fn distance_start(host: bool, recognised: bool, inside_10000: bool, vanilla: bool, copy_in_radius: bool) -> bool {
    host && recognised && inside_10000 && !vanilla && copy_in_radius
}

/// The host's plan for a guest-walker intro it is far from (decisions 4, 7 and 12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostFar {
    /// The guest offers no intro capability (build 24): the original handler runs, the host plays it with no warp.
    Viewer,
    /// Decision 4's hold: the host sends the 0x68, holds its start until the walker's scene ends, then releases.
    Hold,
    /// Decision 7: the walker's game runs the boss on granted blocks (reserved in build 25).
    FarFight,
    /// The block is not loaded on the host and no grant: the walk is refused (the last resort).
    Refuse,
}

/// The host's plan (pure): no [`caps::INTRO_WALKER`] in the peer's fresh hello -> viewer; a granted far fight -> far
/// fight; else the hold when the block is loaded on the host, the refusal when it is not.
pub fn host_far_plan(peer_caps: u8, grant_ok: Option<bool>, block_loaded_here: bool) -> HostFar {
    if peer_caps & caps::INTRO_WALKER == 0 {
        HostFar::Viewer
    } else if grant_ok == Some(true) {
        HostFar::FarFight
    } else if block_loaded_here {
        HostFar::Hold
    } else {
        HostFar::Refuse
    }
}

/// How a far fight ended (decision 7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FarEnd {
    Kill,
    Wipe,
    Left,
}

impl FarEnd {
    pub fn text(self) -> &'static str {
        match self {
            FarEnd::Kill => "kill",
            FarEnd::Wipe => "wipe",
            FarEnd::Left => "left",
        }
    }
}

/// Whether a far fight's grant ends (decision 7): the walker's death reload is the wipe; no granted block loaded on its
/// game for [`GRANT_UNLOADED`], a travel or a session end is a leave.
pub fn grant_ends(walker_dead_reload: bool, blocks_unloaded_for: Duration, travel: bool, session_end: bool) -> Option<FarEnd> {
    if walker_dead_reload {
        Some(FarEnd::Wipe)
    } else if travel || session_end || blocks_unloaded_for >= GRANT_UNLOADED {
        Some(FarEnd::Left)
    } else {
        None
    }
}

/// Whether a fight term is answered "not in a fight" on this game (decision 11): a fight this player was judged far from
/// and has not entered by its own fog.
pub fn far_fight_term(judged_far: bool, entered: bool) -> bool {
    judged_far && !entered
}

/// Whether a followed world reset waits (decision 11): this game's own boss fight is on and it is a fight this guest
/// walked into (`walked_here`: the host's notice named this guest the walker this load; review fix: a fight the host
/// started, such as a scripted loss's, never defers).
pub fn reset_waits(own_fight_on: bool, walked_here: bool) -> bool {
    own_fight_on && walked_here
}

/// Whether the host's move waits for this guest (decision 11): as [`reset_waits`], and at most [`OFFER_HOLD_MAX`]
/// (`held_for`) in all (review fix: a move the host made out of its own fight, as the Grafted Scion's scripted loss, is
/// followed as build 24 did).
pub fn offer_waits(own_fight_on: bool, walked_here: bool, held_for: Duration) -> bool {
    own_fight_on && walked_here && held_for < OFFER_HOLD_MAX
}

/// Whether the host confirms a walker's lone death in a fight the host was judged far from (decision 9, review fix: by
/// this host's own reads, since a dead guest's place says neither dead nor fight): the far record of this load, the host
/// not entered and not in a fight of its own, the walker's copy dead, and no other living player copy (one is
/// conservative: build 24's hold).
pub fn absent_walker_wipe(far_record: bool, entered: bool, host_fight_on: bool, walker_dead: bool, others_alive: u32) -> bool {
    far_record && !entered && !host_fight_on && walker_dead && others_alive == 0
}

/// Whether the walker guest is told the host left its fight's area (decision 11's fallback): this guest walked in while
/// the host was far, its own fight is on, and the host's fresh block is known not to hold the fight's block.
pub fn host_left(walked_far: bool, own_fight_on: bool, host_block: Option<u32>, fight_block: u32) -> bool {
    walked_far && own_fight_on && host_block.is_some_and(|h| host_has_block(h, fight_block) == Some(false))
}

/// A short word naming one player in a broadcast (FNV-1a of its Steam id's bytes): the receiver compares its own.
pub fn player_word(steam: u64) -> u32 {
    steam.to_le_bytes().iter().fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(*b)).wrapping_mul(0x0100_0193))
}

/// The kind 51 words of an absent-fight wipe (decision 9, review fix): the fight's blocks as `wipe::blocks_text`, then
/// `|p` and the target's [`player_word`]. A build 24 game cannot read the blocks and ignores it.
pub fn absent_text(blocks: &str, target: u64) -> String {
    format!("{blocks}|p{:08x}", player_word(target))
}

/// Splits kind 51 words into the blocks' text and the target word (no target: every receiver, as build 24's notice);
/// `None` when the target word does not read.
pub fn split_absent(who: &str) -> Option<(&str, Option<u32>)> {
    match who.split_once("|p") {
        None => Some((who, None)),
        Some((blocks, word)) => u32::from_str_radix(word, 16).ok().map(|w| (blocks, Some(w))),
    }
}

/// Whether this player acts on a kind 51 with `target` (none: everyone, as build 24's notice).
pub fn notice_names_me(target: Option<u32>, me: Option<u64>) -> bool {
    target.is_none_or(|t| me.is_some_and(|m| player_word(m) == t))
}

/// Whether this game offers [`caps::INTRO_WALKER`] (decision 12, review fix): every hook the intro needs is in (the
/// bank-2002 handler, the skip prompt check, the skip request) and the scene's id match reads as expected.
pub fn offers_walker(switch: bool, handler: bool, prompt: bool, skip: bool, scene_match: bool) -> bool {
    switch && handler && prompt && skip && scene_match
}

/// Whether the host has a fog's block loaded, judged from the host's place (decision 7's fallback): the fog's chunk
/// ([`nearby::same_chunk`]), or another block of the same legacy area (a legacy dungeon streams its blocks together).
pub fn loaded_with(host_block: u32, fog_block: u32) -> bool {
    let open = |b: u32| matches!(b >> 24, 60 | 61);
    nearby::same_chunk(host_block, fog_block) || (!open(host_block) && !open(fog_block) && host_block >> 24 == fog_block >> 24)
}

/// Whether the host has a fog's block loaded, when it can be told from the blocks alone: the same chunk -> yes; two
/// legacy blocks -> the same area; two open-world tiles out of one chunk -> no; an open-world tile and a legacy block
/// -> unknown (a legacy dungeon also streams in from the open world around it).
pub fn host_has_block(host_block: u32, fog_block: u32) -> Option<bool> {
    let open = |b: u32| matches!(b >> 24, 60 | 61);
    if nearby::same_chunk(host_block, fog_block) {
        return Some(true);
    }
    match (open(host_block), open(fog_block)) {
        (false, false) => Some(host_block >> 24 == fog_block >> 24),
        (true, true) => Some(false),
        _ => None,
    }
}

/// Whether a guest's first walk into a boss fog is refused (decision 7's last resort, while the far fight is not
/// built): the rule on (`intro_by_walker` and `intro_far_none`), the host offering the intro capability, the host's
/// boss-start list for its current load received and the fog's block in none of its running starts' blocks, and the
/// host's place known not to hold the block ([`host_has_block`]). Anything unknown keeps build 24's guest-first fog.
pub fn refuse_walk(rule: bool, host_caps: u8, host_starts: Option<&[(u32, u32)]>, host_block: Option<u32>, fog_block: u32) -> bool {
    if !rule || host_caps & caps::INTRO_WALKER == 0 {
        return false;
    }
    let Some(starts) = host_starts else { return false };
    if starts.iter().any(|&(_, block)| block == fog_block) {
        return false;
    }
    host_block.is_some_and(|h| host_has_block(h, fog_block) == Some(false))
}

/// What the host does with a walker's skip word (decision 6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkipAct {
    /// Not from the walker of an open intro: ignored.
    Refuse,
    /// The host plays that id: it calls its own skip (its master sync sends 0x39).
    CallSkip,
    /// The host does not play that id: it sends 0x39 {id} itself.
    Send39,
}

/// The host's answer to a skip word (decision 6): only from the walker during that intro.
pub fn skip_act(from_walker: bool, intro_open: bool, host_plays_id: bool) -> SkipAct {
    if !from_walker || !intro_open {
        SkipAct::Refuse
    } else if host_plays_id {
        SkipAct::CallSkip
    } else {
        SkipAct::Send39
    }
}

/// Whether the walker guest sets its own skip bit (decision 6's fallback): no "skipping" state within [`SKIP_ACK`] of
/// its press, while the scene still plays.
pub fn skip_fallback(since_press: Duration, skip_seen: bool, playing: bool) -> bool {
    playing && !skip_seen && since_press >= SKIP_ACK
}

/// Whether the host's prompt comes back (decision 6): the walker left or died, the scene ended, or the walker's skip was
/// not answered for [`PROMPT_BACK`].
pub fn prompt_back(walker_gone: bool, scene_ended: bool, unanswered_for: Option<Duration>) -> bool {
    walker_gone || scene_ended || unanswered_for.is_some_and(|d| d >= PROMPT_BACK)
}

/// The intro notice (progress kind 62, host -> guest before the 0x68): the event (the message id), its key, the
/// cutscene, the walker (Steam id, 0 = the host) and whether the host sees it (near: plays it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notice {
    pub key: u32,
    pub cutscene: i32,
    pub walker: u64,
    pub host_sees: bool,
}

/// The notice's words (the `who` of its progress word).
pub fn notice_text(n: Notice) -> String {
    format!("intro1 {:x} {} {:x} {}", n.key, n.cutscene, n.walker, u8::from(n.host_sees))
}

/// Reads a notice's words (None for anything else).
pub fn parse_notice(text: &str) -> Option<Notice> {
    let mut parts = text.split_whitespace();
    if parts.next()? != "intro1" {
        return None;
    }
    let key = u32::from_str_radix(parts.next()?, 16).ok()?;
    let cutscene = parts.next()?.parse().ok()?;
    let walker = u64::from_str_radix(parts.next()?, 16).ok()?;
    let host_sees = match parts.next()? {
        "1" => true,
        "0" => false,
        _ => return None,
    };
    parts.next().is_none().then_some(Notice { key, cutscene, walker, host_sees })
}

/// A scene phase (progress kind 64, guest -> host): started or ended, and an end skipped or natural.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Started,
    Ended { skipped: bool },
}

pub fn phase_text(p: Phase) -> &'static str {
    match p {
        Phase::Started => "started",
        Phase::Ended { skipped: false } => "ended natural",
        Phase::Ended { skipped: true } => "ended skipped",
    }
}

pub fn parse_phase(text: &str) -> Option<Phase> {
    match text.trim() {
        "started" => Some(Phase::Started),
        "ended natural" => Some(Phase::Ended { skipped: false }),
        "ended skipped" => Some(Phase::Ended { skipped: true }),
        _ => None,
    }
}

/// The host's running boss starts (progress kind 65, host -> guest, on change): (event id, map block) of every
/// recognised boss start whose test ran in the last seconds of its current load, then ` @` and the host's own map block
/// when read (review fix: the guest's refusal and its "host left" line need a fresh host block; places are sent only
/// around deaths). Kind 65 is new in build 25, so only build 25 games read it.
pub fn starts_text(starts: &[(u32, u32)], host_block: Option<u32>) -> String {
    let words: Vec<String> = starts.iter().map(|(id, block)| format!("{id}:{block:x}")).collect();
    match host_block {
        Some(b) => format!("starts1 {} @{b:x}", words.join(",")),
        None => format!("starts1 {}", words.join(",")),
    }
}

/// The host's start list (event id, map block) and its own block, as kind 65 carries them.
pub type Starts = (Vec<(u32, u32)>, Option<u32>);

/// [`starts_text`] read back: the list and the host's block.
pub fn parse_starts(text: &str) -> Option<Starts> {
    let rest = text.strip_prefix("starts1")?.trim();
    let (rest, host_block) = match rest.split_once('@') {
        Some((list, b)) => (list.trim(), Some(u32::from_str_radix(b.trim(), 16).ok()?)),
        None => (rest, None),
    };
    if rest.is_empty() {
        return Some((Vec::new(), host_block));
    }
    let list = rest
        .split(',')
        .map(|w| {
            let (id, block) = w.split_once(':')?;
            Some((id.parse().ok()?, u32::from_str_radix(block, 16).ok()?))
        })
        .collect::<Option<Vec<_>>>()?;
    Some((list, host_block))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boss_start::tests::{GODRICK_10002810, MARGIT_10002860};
    use crate::fog_rules::covers_intro;

    #[test]
    fn walker_choice() {
        assert_eq!(walker(true, None, false), Walker::Host);
        assert_eq!(walker(false, Some(7), false), Walker::Peer(7));
        // A guest recorded before the host's own body: the guest walked in first.
        assert_eq!(walker(true, Some(7), false), Walker::Peer(7));
        // Both in one frame: the host.
        assert_eq!(walker(true, Some(7), true), Walker::Host);
        // Nothing recorded and no body: the game's own intro (the host).
        assert_eq!(walker(false, None, false), Walker::Host);
    }

    #[test]
    fn covers_cutscene_on_10002810_and_10002860() {
        // Margit: the test at 29 guards 2002[11] at 30; the one at 27 guards 2009[8] (another world test lies between).
        assert_eq!(MARGIT_10002860[29], (1003, 12));
        assert_eq!(MARGIT_10002860[30], (2002, 11));
        assert!(covers_intro(&MARGIT_10002860, 29, Some(1)));
        for n in 1..=4 {
            assert!(!covers_intro(&MARGIT_10002860, 27, Some(n)), "skip {n}");
        }
        // Godrick: 40 guards 2002[11] at 41; 38 does not.
        assert_eq!(GODRICK_10002810[41], (2002, 11));
        assert!(covers_intro(&GODRICK_10002810, 40, Some(1)));
        assert!(!covers_intro(&GODRICK_10002810, 38, Some(2)));
        // A skip of 0 lines, an unread argument, a non-test or 2002[3] alone: not the intro's test.
        assert!(!covers_intro(&MARGIT_10002860, 29, Some(0)));
        assert!(!covers_intro(&MARGIT_10002860, 29, None));
        assert!(!covers_intro(&MARGIT_10002860, 30, Some(1)));
        assert!(!covers_intro(&[(1003, 12), (2002, 3)], 0, Some(1)));
        assert!(covers_intro(&[(1003, 12), (2002, 12)], 0, Some(1)));
        // A goto to its label, an end test.
        assert!(covers_intro(&[(1003, 13), (2002, 11), (1014, 4)], 0, Some(4)));
        assert!(!covers_intro(&[(1003, 13), (1014, 4), (2002, 11)], 0, Some(4)));
        assert!(!covers_intro(&[(1003, 13), (2002, 11)], 0, Some(4)));
        assert!(covers_intro(&[(1003, 14), (1000, 3), (2002, 11)], 0, None));
    }

    #[test]
    fn the_0x68_decision_table() {
        // (known start, near, running) -> answer
        let table = [
            (false, false, false, Answer68::Vanilla),
            (false, true, true, Answer68::Vanilla),
            (false, false, true, Answer68::Vanilla),
            (true, true, true, Answer68::Vanilla),
            (true, false, true, Answer68::Drop),
            (true, true, false, Answer68::Drop),
            (true, false, false, Answer68::Drop),
        ];
        for (known, near, running, want) in table {
            assert_eq!(on_0x68(known, near, running), want, "{known} {near} {running}");
        }
    }

    #[test]
    fn orphan_guard() {
        assert!(super::orphan_guard(true));
        assert!(!super::orphan_guard(false));
    }

    #[test]
    fn prompt_table() {
        assert_eq!(prompt(Role::Guest, true, true), Some(true));
        assert_eq!(prompt(Role::Guest, true, false), None);
        assert_eq!(prompt(Role::Guest, false, true), None);
        assert_eq!(prompt(Role::Host, true, false), Some(false));
        assert_eq!(prompt(Role::Host, true, true), Some(false));
        assert_eq!(prompt(Role::Host, false, true), None);
    }

    #[test]
    fn release_table() {
        let s = Duration::from_secs;
        assert_eq!(release(false, true, false, Some(s(1)), s(1)), None);
        assert_eq!(release(false, false, false, Some(s(4)), s(4)), None);
        assert_eq!(release(false, false, false, Some(s(5)), s(5)), Some(ReleaseWhy::NoScene));
        assert_eq!(release(false, true, false, Some(s(60)), s(60)), None);
        assert_eq!(release(true, true, false, Some(s(60)), s(60)), Some(ReleaseWhy::SceneEnded));
        assert_eq!(release(false, true, true, Some(s(1)), s(1)), Some(ReleaseWhy::WalkerGone));
        assert_eq!(release(false, true, false, Some(s(180)), s(180)), Some(ReleaseWhy::TimeLimit));
        // The scene end wins over the rest.
        assert_eq!(release(true, false, true, Some(s(200)), s(200)), Some(ReleaseWhy::SceneEnded));
    }

    /// Review fix: the 5 s count from the host's own 0x68 send, never from the hold's first frame; a started scene is
    /// held until its end (or the walker goes, or 180 s).
    #[test]
    fn no_scene_counts_from_the_send() {
        let s = Duration::from_secs;
        // Held 6 s but sent only 2 s ago (a slow first frame): still waits.
        assert_eq!(release(false, false, false, Some(s(2)), s(6)), None);
        // Not sent yet: never "no scene".
        assert_eq!(release(false, false, false, None, s(30)), None);
        assert_eq!(release(false, false, false, None, s(180)), Some(ReleaseWhy::TimeLimit));
        // A late start (after the 5 s) arriving before the check: held.
        assert_eq!(release(false, true, false, Some(s(9)), s(9)), None);
    }

    /// Review fix: the far host frees the walker's follower end with an early 0x66, once, after the scene started.
    #[test]
    fn the_end_word_goes_once_after_the_start() {
        assert!(!end_early(false, false));
        assert!(end_early(true, false));
        assert!(!end_early(true, true));
    }

    /// Review fix: the far host counts as entered once its body comes near the boss in the fight's chunk.
    #[test]
    fn the_host_enters_by_coming_near_the_boss() {
        assert!(entered_by(true, Some(10.0)));
        assert!(entered_by(true, Some(ENTER_M)));
        assert!(!entered_by(true, Some(ENTER_M + 0.1)));
        assert!(!entered_by(true, None));
        assert!(!entered_by(false, Some(1.0)));
    }

    /// Review fix: a guest that walked in never drops its own 0x68, even before the host's notice arrives; a third
    /// player judges itself against the walker the notice names, else the host.
    #[test]
    fn the_0x68_anchor() {
        let (me, host, other) = (Some(5u64), 1u64, 9u64);
        assert_eq!(anchor_for_0x68(true, None, me, host), Anchor68::Mine);
        assert_eq!(anchor_for_0x68(true, Some(other), me, host), Anchor68::Mine);
        assert_eq!(anchor_for_0x68(false, Some(5), me, host), Anchor68::Mine);
        assert_eq!(anchor_for_0x68(false, Some(other), me, host), Anchor68::Walker(other));
        assert_eq!(anchor_for_0x68(false, Some(0), me, host), Anchor68::Host(host));
        assert_eq!(anchor_for_0x68(false, None, me, host), Anchor68::Host(host));
        assert_eq!(anchor_for_0x68(false, Some(5), None, host), Anchor68::Walker(5));
    }

    /// Review fix: a drop record lives for its whole load (an orphan wait would block the single wait slot).
    #[test]
    fn a_drop_is_kept_for_the_load() {
        assert!(keep_drop(7, 7));
        assert!(!keep_drop(7, 8));
    }

    /// Review fix: the absent-fight wipe by the host's own reads; the kind 51 words name their target.
    #[test]
    fn the_absent_walker_wipe() {
        assert!(absent_walker_wipe(true, false, false, true, 0));
        assert!(!absent_walker_wipe(false, false, false, true, 0));
        assert!(!absent_walker_wipe(true, true, false, true, 0));
        assert!(!absent_walker_wipe(true, false, true, true, 0));
        assert!(!absent_walker_wipe(true, false, false, false, 0));
        assert!(!absent_walker_wipe(true, false, false, true, 1));
        let text = absent_text("0a000000", 0x1100_0000_0000_0002);
        let (blocks, target) = split_absent(&text).expect("reads");
        assert_eq!(blocks, "0a000000");
        assert!(notice_names_me(target, Some(0x1100_0000_0000_0002)));
        assert!(!notice_names_me(target, Some(0x1100_0000_0000_0003)));
        assert!(!notice_names_me(target, None));
        // Build 24's notice (no target): everyone.
        assert_eq!(split_absent("0a000000,0a010000"), Some(("0a000000,0a010000", None)));
        assert!(notice_names_me(None, Some(3)));
        assert_eq!(split_absent("0a000000|pzz"), None);
        // A build 24 game cannot read the targeted blocks, so it ignores the notice.
        assert!(crate::wipe::parse_blocks(&text).is_none());
    }

    /// Review fix: a fight the host started (a scripted loss) never holds the guest's follow or defers its reset.
    #[test]
    fn only_a_walked_fight_holds_the_follow() {
        let s = Duration::from_secs;
        assert!(offer_waits(true, true, s(0)));
        assert!(!offer_waits(true, false, s(0)));
        assert!(!offer_waits(false, true, s(0)));
        assert!(!offer_waits(true, true, OFFER_HOLD_MAX));
        assert!(reset_waits(true, true));
        assert!(!reset_waits(true, false));
    }

    #[test]
    fn the_host_left_line_needs_a_known_unloaded_block() {
        let fog = 0x0A00_0000;
        assert!(host_left(true, true, Some(0x0B00_0000), fog));
        assert!(!host_left(true, true, Some(0x0A01_0000), fog));
        assert!(!host_left(true, true, None, fog));
        assert!(!host_left(true, true, Some(0x3C2A_2400), fog));
        assert!(!host_left(false, true, Some(0x0B00_0000), fog));
        assert!(!host_left(true, false, Some(0x0B00_0000), fog));
    }

    #[test]
    fn the_capability_needs_every_hook() {
        assert!(offers_walker(true, true, true, true, true));
        for i in 0..5 {
            let mut v = [true; 5];
            v[i] = false;
            assert!(!offers_walker(v[0], v[1], v[2], v[3], v[4]), "{i}");
        }
    }

    #[test]
    fn distance_start_table() {
        assert!(distance_start(true, true, true, false, true));
        assert!(!distance_start(false, true, true, false, true));
        assert!(!distance_start(true, false, true, false, true));
        assert!(!distance_start(true, true, false, false, true));
        assert!(!distance_start(true, true, true, true, true));
        assert!(!distance_start(true, true, true, false, false));
    }

    #[test]
    fn host_far_plan_needs_the_capability() {
        assert_eq!(host_far_plan(0, Some(true), true), HostFar::Viewer);
        assert_eq!(host_far_plan(caps::ALL & !caps::INTRO_WALKER, None, true), HostFar::Viewer);
        assert_eq!(host_far_plan(caps::INTRO_WALKER, None, true), HostFar::Hold);
        assert_eq!(host_far_plan(caps::INTRO_WALKER, Some(false), true), HostFar::Hold);
        assert_eq!(host_far_plan(caps::INTRO_WALKER, None, false), HostFar::Refuse);
        assert_eq!(host_far_plan(caps::INTRO_WALKER, Some(true), false), HostFar::FarFight);
    }

    #[test]
    fn grant_ends_table() {
        let s = Duration::from_secs;
        assert_eq!(grant_ends(false, s(0), false, false), None);
        assert_eq!(grant_ends(false, s(4), false, false), None);
        assert_eq!(grant_ends(true, s(0), false, false), Some(FarEnd::Wipe));
        assert_eq!(grant_ends(false, s(5), false, false), Some(FarEnd::Left));
        assert_eq!(grant_ends(false, s(0), true, false), Some(FarEnd::Left));
        assert_eq!(grant_ends(false, s(0), false, true), Some(FarEnd::Left));
        assert_eq!(FarEnd::Kill.text(), "kill");
    }

    #[test]
    fn reset_and_offer_wait_for_own_fight() {
        assert!(reset_waits(true, true));
        assert!(!reset_waits(false, true));
        assert!(offer_waits(true, true, Duration::ZERO));
        assert!(!offer_waits(false, true, Duration::ZERO));
    }

    #[test]
    fn far_fight_term_table() {
        assert!(far_fight_term(true, false));
        assert!(!far_fight_term(true, true));
        assert!(!far_fight_term(false, false));
        assert!(!far_fight_term(false, true));
    }

    #[test]
    fn the_refusal_needs_a_known_unloaded_block() {
        let fog = 0x0A00_0000;
        let w = caps::INTRO_WALKER;
        let leyndell = 0x0B00_0000;
        // The host in another legacy area, its list without the fog's block: refused.
        assert!(refuse_walk(true, w, Some(&[]), Some(leyndell), fog));
        // The host's list holds a start in the fog's block: loaded there.
        assert!(!refuse_walk(true, w, Some(&[(10002800, fog)]), Some(leyndell), fog));
        // The host in the same legacy area: loaded.
        assert!(!refuse_walk(true, w, Some(&[]), Some(0x0A01_0000), fog));
        // The host in the open world near a legacy dungeon: unknown, so not refused.
        assert!(!refuse_walk(true, w, Some(&[]), Some(0x3C2A_2400), fog));
        assert_eq!(host_has_block(0x3C2A_2400, fog), None);
        // Open-world fogs: another chunk is refused, the chunk is not.
        assert!(refuse_walk(true, w, Some(&[]), Some(0x3C2C_2400), 0x3C2A_2400));
        assert!(!refuse_walk(true, w, Some(&[]), Some(0x3C2B_2400), 0x3C2A_2400));
        // Anything unknown, an old host or the rule off: build 24.
        assert!(!refuse_walk(true, w, None, Some(leyndell), fog));
        assert!(!refuse_walk(true, w, Some(&[]), None, fog));
        assert!(!refuse_walk(true, 0, Some(&[]), Some(leyndell), fog));
        assert!(!refuse_walk(false, w, Some(&[]), Some(leyndell), fog));
        // Open-world fogs: the chunk rule.
        assert!(loaded_with(0x3C2B_2400, 0x3C2A_2400));
        assert!(!loaded_with(0x3C2C_2400, 0x3C2A_2400));
    }

    #[test]
    fn the_skip_goes_through_the_host_only_from_the_walker() {
        assert_eq!(skip_act(true, true, true), SkipAct::CallSkip);
        assert_eq!(skip_act(true, true, false), SkipAct::Send39);
        assert_eq!(skip_act(false, true, true), SkipAct::Refuse);
        assert_eq!(skip_act(true, false, true), SkipAct::Refuse);
        let ms = Duration::from_millis;
        assert!(!skip_fallback(ms(400), false, true));
        assert!(skip_fallback(ms(500), false, true));
        assert!(!skip_fallback(ms(900), true, true));
        assert!(!skip_fallback(ms(900), false, false));
        assert!(prompt_back(true, false, None));
        assert!(prompt_back(false, true, None));
        assert!(!prompt_back(false, false, Some(ms(1_999))));
        assert!(prompt_back(false, false, Some(ms(2_000))));
    }

    #[test]
    fn the_words_round_trip() {
        let n = Notice { key: 0xdead_beef, cutscene: 10_000_000, walker: 0x1100_0000_0000_0002, host_sees: false };
        assert_eq!(parse_notice(&notice_text(n)), Some(n));
        let h = Notice { walker: 0, host_sees: true, cutscene: -1, ..n };
        assert_eq!(parse_notice(&notice_text(h)), Some(h));
        for junk in ["", "intro1", "intro2 1 2 3 1", "intro1 1 2 3 2", "intro1 1 2 3 1 9", "intro1 zz 2 3 1"] {
            assert_eq!(parse_notice(junk), None, "{junk:?}");
        }
        for p in [Phase::Started, Phase::Ended { skipped: true }, Phase::Ended { skipped: false }] {
            assert_eq!(parse_phase(phase_text(p)), Some(p));
        }
        assert_eq!(parse_phase("ended"), None);
        let list = [(10002860u32, 0x0A00_0000u32), (31032810, 0x1F03_0000)];
        assert_eq!(parse_starts(&starts_text(&list, None)), Some((list.to_vec(), None)));
        assert_eq!(parse_starts(&starts_text(&list, Some(0x0A01_0000))), Some((list.to_vec(), Some(0x0A01_0000))));
        assert_eq!(parse_starts(&starts_text(&[], None)), Some((Vec::new(), None)));
        assert_eq!(parse_starts(&starts_text(&[], Some(0x3C2A_2400))), Some((Vec::new(), Some(0x3C2A_2400))));
        assert_eq!(parse_starts("starts1 1:zz"), None);
        assert_eq!(parse_starts("starts1 1:a @zz"), None);
        assert_eq!(parse_starts("combat1 3"), None);
    }
}
