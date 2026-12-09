//! The game's own banners for the other players (docs/plans/2026-12-08/09-the-games-own-banners.md, owner rulings R2 and
//! R3, live switches `grace_banner_near` and `boss_banner_far`, PORT item 151): the pure decisions behind the cdylib's
//! `game_banner.rs` and `flag_sync.rs`.
//!
//! - R2: a partner near a grace another player discovers gets the game's LOST GRACE DISCOVERED banner (FeTextEffectParam
//!   row [`GRACE_ROW`], its sound and the place-name popup), as if it had found it; a far one gets our text.
//! - R3: our "defeated a great enemy" text is gone; every player gets the game's felled banner at every boss kill, near
//!   or far, once: a game that ran the boss's own defeat script shows it itself, the others get it from us with the
//!   killer's banner type.
//!
//! Static analysis of 2.7.2.0 (read-only, PORT item 151): the full-screen banner is one request field (CSFeMan +0x3760,
//! -1 when idle, reset by the front end when it takes it); the row carries the sound (`se_id`), which the front end's
//! banner job plays itself. A Lua event goes out as session message 0x0e, 16 bytes: family, event id, two arguments.

use std::time::{Duration, Instant};

/// FeTextEffectParam row of LOST GRACE DISCOVERED (the touch's TextEffect handler asks for it).
pub const GRACE_ROW: i32 = 11;
/// The rows 2003[12]'s type map gives the felled banners (EMEVD banner types 15-20 and 27).
pub const BOSS_ROWS: [i32; 7] = [1, 2, 3, 4, 6, 9, 0x16];
/// The Lua event family of the grace touch and the boss kill.
pub const FAMILY: u32 = 0x36;
/// A grace's first touch (`OnEvent_BonfireFirstLvUp` raises it to every game; argument 1 = the grace's entity).
pub const EVENT_TOUCH: u32 = 0xFEF;
/// A boss kill (2003[12] raises it; argument 1 = the boss's entity, argument 2 = the banner row).
pub const EVENT_KILL: u32 = 0xFD2;

/// A received grace waits this long before it is decided (the game's own banner comes 0.6 s after its touch; an own
/// touch landing in the wait cancels ours).
pub const GRACE_DECIDE_AFTER: Duration = Duration::from_millis(500);
/// A grace banner whose slot stays busy this long falls back to our text.
pub const GRACE_TRY: Duration = Duration::from_secs(5);
/// An own touch or own row-11 banner this close to the partner's discovery: this player had its own banner.
pub const OWN_WINDOW: Duration = Duration::from_secs(3);
/// A grace that lights here this soon after a partner's touch (and no own touch) was lit by that touch.
pub const TOUCH_LIGHT: Duration = Duration::from_millis(1500);
/// A grace lit here by a partner's touch this recently was not "lit before" the partner's report.
pub const LIT_RECENT: Duration = Duration::from_secs(15);
/// "Site of grace added to your own world" is logged only when the grace was announced this recently.
pub const ADDED_HIDE: Duration = Duration::from_secs(5);
/// A peer's kill waits this long for this game's own banner.
pub const BOSS_HOLD: Duration = Duration::from_secs(2);
/// ... and up to this long while this game's own fight is on.
pub const BOSS_FIGHT_HOLD: Duration = Duration::from_secs(8);
/// A far banner not shown by then is given up.
pub const BOSS_GIVE_UP: Duration = Duration::from_secs(60);
/// A game felled banner this close to a peer's kill was this game's own.
pub const BOSS_OWN_WINDOW: Duration = Duration::from_secs(10);
/// A game request with a boss row counts as a felled banner only this close to an own or peer kill event of the same
/// boss entity ([`kill_gap`]; research R-f: other Lua handlers reach the same request function).
pub const BOSS_REQ_NEAR_KILL: Duration = Duration::from_secs(3);
/// docs/plans/2026-12-09b/09 decision 2 (PORT item 178): an own press at a grace this long before (or any time after)
/// the partner's report of that grace makes the decision wait for this game's own touch.
pub const OWN_PRESS_BEFORE: Duration = Duration::from_secs(2);
/// ... for at most this long after the report (logs of builds 25-26: an own touch event leaves 0.9-1.7 s after the
/// press).
pub const OWN_PRESS_WAIT: Duration = Duration::from_millis(2500);
/// One banner per boss entity within this time, whichever channel (0x0e or kind 68) brought it.
pub const KILL_DEDUPE: Duration = Duration::from_secs(60);
/// The boss setter arm sends kind 68 only for an own kill event this fresh.
pub const OWN_KILL_FRESH: Duration = Duration::from_secs(2);

/// Why a partner's discovery shows nothing here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraceSkip {
    /// This player touched the grace itself within [`OWN_WINDOW`] (the game gave it its own banner).
    OwnTouch,
    /// The game raised its own row-11 banner here within [`OWN_WINDOW`].
    OwnBanner,
    /// The grace was on here before the partner found it (as in solo: no banner, no text).
    LitBefore,
    /// Already announced this session.
    Announced,
}

/// What a partner's discovery shows here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraceShow {
    /// The game's banner (and the place-name popup).
    Banner,
    /// Our text "<who> discovered <place>".
    Text,
    Skip(GraceSkip),
    /// docs/plans/2026-12-09b/09: this player pressed at the grace just before (or after) the report; wait for its own
    /// touch (decided again on the next frame).
    Wait,
}

impl GraceSkip {
    pub fn text(self) -> &'static str {
        match self {
            GraceSkip::OwnTouch => "own touch",
            GraceSkip::OwnBanner => "own banner",
            GraceSkip::LitBefore => "lit before",
            GraceSkip::Announced => "announced",
        }
    }
}

/// Spec 2026-12-09b/09 decision 2 (pure): whether a partner's report waits for this game's own touch. `press_age`: the
/// age of this player's last press at the report's grace (None: none kept); `report_age`: the report's age. A press up
/// to [`OWN_PRESS_BEFORE`] before the report, or after it, waits until the report is [`OWN_PRESS_WAIT`] old.
pub fn own_press_pending(press_age: Option<Duration>, report_age: Duration) -> bool {
    press_age.is_some_and(|p| p.saturating_sub(report_age) <= OWN_PRESS_BEFORE) && report_age < OWN_PRESS_WAIT
}

/// The decision for a partner's grace discovery (decision 3, then decision 2): the skips first; then a pending own press
/// (spec 2026-12-09b/09) waits; then near -> the banner, far or not judged (`None`) -> our text.
pub fn grace_banner(
    own_touch_within_3s: bool,
    own_press_pending: bool,
    own_row11_within_3s: bool,
    lit_before: bool,
    announced: bool,
    near: Option<bool>,
) -> GraceShow {
    if own_touch_within_3s {
        GraceShow::Skip(GraceSkip::OwnTouch)
    } else if own_row11_within_3s {
        GraceShow::Skip(GraceSkip::OwnBanner)
    } else if lit_before {
        GraceShow::Skip(GraceSkip::LitBefore)
    } else if announced {
        GraceShow::Skip(GraceSkip::Announced)
    } else if own_press_pending {
        GraceShow::Wait
    } else if near == Some(true) {
        GraceShow::Banner
    } else {
        GraceShow::Text
    }
}

/// Whether this player counts as near a partner's grace (decision 2): the batch's rule ([`crate::nearby`]) with the grace
/// as the anchor, and this player active, alive, not loading and not held as a spectator.
pub fn grace_near(near: crate::nearby::Near, alive: bool, active: bool, loading: bool, spectating: bool) -> bool {
    near.near && grace_showable(alive, active, loading, spectating)
}

/// Whether this player can still be shown a grace banner: active, alive, not loading, not held as a spectator. Checked
/// at the decision and again before every retry into a busy slot (a load or death after the decision falls back to
/// our text instead of a banner over the load or the death screen).
pub fn grace_showable(alive: bool, active: bool, loading: bool, spectating: bool) -> bool {
    alive && active && !loading && !spectating
}

/// What lit a grace here (the setter's off -> on edge).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightSource {
    /// This game's own touch (an own 4079 out within [`TOUCH_LIGHT`]).
    OwnTouch,
    /// A partner's touch (a partner's 4079 in within [`TOUCH_LIGHT`], no own one).
    PartnerTouch,
    /// Anything else (a script, our own write, a rest).
    Other,
}

impl LightSource {
    pub fn text(self) -> &'static str {
        match self {
            LightSource::OwnTouch => "own touch",
            LightSource::PartnerTouch => "partner touch",
            LightSource::Other => "other",
        }
    }
}

/// The source of a light from the ages of the last own and partner touch of that grace.
pub fn light_source(own_touch_age: Option<Duration>, partner_touch_age: Option<Duration>) -> LightSource {
    if own_touch_age.is_some_and(|a| a <= TOUCH_LIGHT) {
        LightSource::OwnTouch
    } else if partner_touch_age.is_some_and(|a| a <= TOUCH_LIGHT) {
        LightSource::PartnerTouch
    } else {
        LightSource::Other
    }
}

/// Whether a light is sent to the others as this player's discovery (decision 4): not one the partner's own touch
/// caused (that would echo the partner's discovery back as this player's). `rule` = `grace_banner_near`.
pub fn reported(source: LightSource, rule: bool) -> bool {
    !(rule && source == LightSource::PartnerTouch)
}

/// Whether the grace was on here before the partner's discovery: on at the report's receipt, and not lit here in the
/// last [`LIT_RECENT`] by the partner's touch (`lit_here`: the age and source of this game's last light of it, if one
/// was seen this session). Only the partner's touch counts as "not before" (the guest's game lights a host's discovery
/// silently); a script light already on here is "lit before" (decision 3: no banner, no text), so a scripted light on
/// both games, each reported to the other, shows nothing on either (as build 24's `already` did).
pub fn lit_before(on_at_receipt: bool, lit_here: Option<(Duration, LightSource)>) -> bool {
    match lit_here {
        _ if !on_at_receipt => false,
        Some((age, LightSource::PartnerTouch)) if age <= LIT_RECENT => false,
        _ => true,
    }
}

/// Whether grace_map's "Site of grace added to your own world" is logged only (decision 4): the touch request came from
/// the partner's 4079, or the grace was announced within [`ADDED_HIDE`]. `rule` = `grace_banner_near`.
pub fn hide_added_notice(rule: bool, from_partner_touch: bool, announced_age: Option<Duration>) -> bool {
    rule && (from_partner_touch || announced_age.is_some_and(|a| a <= ADDED_HIDE))
}

/// Whether a banner row is one of the felled banners a peer's kill may carry.
pub fn boss_type_allowed(row: i32) -> bool {
    BOSS_ROWS.contains(&row)
}

/// Why a far banner waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BossWait {
    /// The first [`BOSS_HOLD`]: this game's own banner may still come.
    Hold,
    /// This game's own fight is on: up to [`BOSS_FIGHT_HOLD`].
    Fight,
    Load,
    Cutscene,
    DeathScreen,
    SlotBusy,
}

/// Why a far banner is not shown at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BossDrop {
    /// This game showed its own felled banner (near).
    OwnBanner,
    /// Not shown within [`BOSS_GIVE_UP`].
    TooLate,
    /// The peer's type is not a felled banner row (or none came).
    RefusedType,
}

/// What a peer's kill shows here now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BossShow {
    Wait(BossWait),
    Show,
    Drop(BossDrop),
}

impl BossWait {
    pub fn text(self) -> &'static str {
        match self {
            BossWait::Hold => "hold",
            BossWait::Fight => "own fight on",
            BossWait::Load => "load",
            BossWait::Cutscene => "cutscene",
            BossWait::DeathScreen => "death screen",
            BossWait::SlotBusy => "slot busy",
        }
    }
}

/// Decision 6 for one peer kill, each frame from its receipt (`age`): a refused type or this game's own banner drops it;
/// otherwise it waits [`BOSS_HOLD`] (up to [`BOSS_FIGHT_HOLD`] while this game's fight is on), then until the player can
/// see it (no load, no cutscene, no death screen) and the slot is idle; given up after [`BOSS_GIVE_UP`].
#[allow(clippy::too_many_arguments)]
pub fn boss_banner(
    own_req_within_10s: bool,
    fight_on_here: bool,
    loading: bool,
    cutscene: bool,
    death_screen: bool,
    slot_idle: bool,
    age: Duration,
    allowed_type: bool,
) -> BossShow {
    if !allowed_type {
        return BossShow::Drop(BossDrop::RefusedType);
    }
    if own_req_within_10s {
        return BossShow::Drop(BossDrop::OwnBanner);
    }
    if age >= BOSS_GIVE_UP {
        return BossShow::Drop(BossDrop::TooLate);
    }
    if age < BOSS_HOLD {
        return BossShow::Wait(BossWait::Hold);
    }
    if fight_on_here && age < BOSS_FIGHT_HOLD {
        return BossShow::Wait(BossWait::Fight);
    }
    if loading {
        return BossShow::Wait(BossWait::Load);
    }
    if cutscene {
        return BossShow::Wait(BossWait::Cutscene);
    }
    if death_screen {
        return BossShow::Wait(BossWait::DeathScreen);
    }
    if !slot_idle {
        return BossShow::Wait(BossWait::SlotBusy);
    }
    BossShow::Show
}

/// Whether a request the observe hook saw counts as this game's own felled banner: the game's (not ours), a felled row,
/// and within [`BOSS_REQ_NEAR_KILL`] of an own or peer kill event of the boss in question (`kill_gap`, from
/// [`kill_gap`]; research R-f: other Lua handlers reach the same function with these rows).
pub fn own_boss_request(row: i32, ours: bool, kill_gap: Option<Duration>) -> bool {
    !ours && boss_type_allowed(row) && kill_gap.is_some_and(|g| g <= BOSS_REQ_NEAR_KILL)
}

/// The gap between a game request at `req_at` and the nearest kill event (own 0xFD2, a peer's 0x0e copy or kind 68)
/// of the boss `entity` (research R-f narrowed to the same entity, as the spec says: another boss's kill near this
/// request does not make it this boss's banner). `events`: (entity, when).
pub fn kill_gap(events: &[(u32, Instant)], entity: u32, req_at: Instant) -> Option<Duration> {
    events
        .iter()
        .filter(|(e, _)| *e == entity)
        .map(|(_, at)| if *at >= req_at { *at - req_at } else { req_at - *at })
        .min()
}

/// Whether our banner was doubled: the game's own felled banner came after ours, within [`BOSS_OWN_WINDOW`].
pub fn double_banner(ours_at: Instant, own_at: Instant) -> bool {
    own_at >= ours_at && own_at - ours_at <= BOSS_OWN_WINDOW
}

/// The boss kills seen this session, one per entity within [`KILL_DEDUPE`] whichever channel brought it.
#[derive(Default, Debug)]
pub struct Kills {
    seen: Vec<(u32, Instant)>,
}

impl Kills {
    /// Whether this kill of `entity` is the first within [`KILL_DEDUPE`] (and note it).
    pub fn first(&mut self, entity: u32, now: Instant) -> bool {
        self.seen.retain(|(_, at)| now.saturating_duration_since(*at) < KILL_DEDUPE);
        if self.seen.iter().any(|(e, _)| *e == entity) {
            return false;
        }
        if self.seen.len() >= 32 {
            self.seen.remove(0);
        }
        self.seen.push((entity, now));
        true
    }
}

/// Progress kind 68's `who`: "type|entity|block".
pub fn encode_kill(row: i32, entity: u32, block: u32) -> String {
    format!("{row}|{entity}|{block:#x}")
}

/// [`encode_kill`] read back: (type, entity, block).
pub fn decode_kill(who: &str) -> Option<(i32, u32, u32)> {
    let mut parts = who.split('|');
    let row = parts.next()?.trim().parse().ok()?;
    let entity = parts.next()?.trim().parse().ok()?;
    let block = parts.next()?.trim();
    let block = u32::from_str_radix(block.trim_start_matches("0x"), 16).ok()?;
    Some((row, entity, block))
}

/// One 16-byte Lua event message: (family, id, argument 1, argument 2), little-endian.
pub fn lua_event_full(head: &[u8]) -> Option<(u32, u32, u32, u32)> {
    let word = |i: usize| -> Option<u32> { Some(u32::from_le_bytes(head.get(i..i + 4)?.try_into().ok()?)) };
    Some((word(0)?, word(4)?, word(8)?, word(12)?))
}

/// docs/plans/2026-12-09/08 decision 3 (owner decision 8, PORT item 165): a near partner's discovery gets the game's
/// banner, then our text "<who> discovered <place>" this long after it.
pub const TEXT_AFTER_BANNER: Duration = Duration::from_secs(2);

/// When our text follows a decision (pure): after [`TEXT_AFTER_BANNER`] for a banner, at once for the text alone,
/// never for a skip.
pub fn text_after(show: GraceShow) -> Option<Duration> {
    match show {
        GraceShow::Banner => Some(TEXT_AFTER_BANNER),
        GraceShow::Text => Some(Duration::ZERO),
        GraceShow::Skip(_) | GraceShow::Wait => None,
    }
}

/// Same spec, decisions 1-2 (live switch `partner_touch_request`): partner touches waiting for their grace's block.
pub const TOUCH_PENDING_MAX: usize = 16;
/// A partner touch is tried this many times at most (a request the grace's own check did not take is tried again after
/// its read-back).
pub const TOUCH_TRIES: u8 = 3;
/// The read-back of a requested grace's list entry this long after the request.
pub const TOUCH_READBACK: Duration = Duration::from_secs(3);

/// What this game does with a partner's grace touch now (decisions 1-2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchStep {
    /// Set the game's touch request for it this frame.
    Request,
    /// Keep it for a later frame (its block not loaded, the player not ready, another request this frame).
    Wait(&'static str),
    /// Forget it.
    Drop(&'static str),
}

impl TouchStep {
    pub fn text(self) -> &'static str {
        match self {
            TouchStep::Request => "request",
            TouchStep::Wait(why) | TouchStep::Drop(why) => why,
        }
    }
}

/// The step for one partner touch (pure): the switch on, a session (host or guest), a grace (a BonfireWarpParam entity),
/// not requested yet, the player ready, the grace's block loaded (the request lasts one frame: the game copies it to the
/// latch its grace checks read and clears it; a grace whose check does not run that frame is not lit), and no other
/// request pending this frame (`pending` = the request word is neither 0 nor -1 nor this entity).
pub fn touch_step(switch: bool, session: bool, grace: bool, done: bool, ready: bool, block_loaded: Option<bool>, pending: bool) -> TouchStep {
    if !switch {
        TouchStep::Drop("partner_touch_request off")
    } else if !session {
        TouchStep::Drop("no session")
    } else if !grace {
        TouchStep::Drop("not a grace")
    } else if done {
        TouchStep::Drop("already requested")
    } else if !ready {
        TouchStep::Wait("the player is not ready")
    } else if block_loaded != Some(true) {
        TouchStep::Wait(if block_loaded.is_none() { "the loaded blocks are not read" } else { "its block is not loaded" })
    } else if pending {
        TouchStep::Wait("another request this frame")
    } else {
        TouchStep::Request
    }
}

/// Whether a requested grace's list entry shows it lit the game's way (pure): in this game's list with the level talk
/// env 38 reads (+0x12) above 0. None (the list not read) is not judged.
pub fn entry_lit(item: Option<Option<[u8; 3]>>) -> Option<bool> {
    match item {
        Some(Some([_, _, level])) => Some(level as i8 > 0),
        Some(None) => Some(false),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// docs/plans/2026-12-09/08 decision 3: near -> the banner, then our text 2 s later; far -> our text at once; a skip
    /// -> nothing.
    #[test]
    fn near_gives_banner_then_text() {
        let near = grace_banner(false, false, false, false, false, Some(true));
        assert_eq!(near, GraceShow::Banner);
        assert_eq!(text_after(near), Some(Duration::from_secs(2)));
        let far = grace_banner(false, false, false, false, false, Some(false));
        assert_eq!(text_after(far), Some(Duration::ZERO));
        assert_eq!(text_after(grace_banner(false, false, false, true, false, Some(true))), None, "lit before");
        assert_eq!(text_after(grace_banner(true, false, false, false, false, Some(true))), None, "own touch");
    }

    /// Same spec, decisions 1-2: a partner's touch is requested once, only with its block loaded and the player ready.
    #[test]
    fn a_partner_touch_is_requested_once_its_block_is_loaded() {
        assert_eq!(touch_step(true, true, true, false, true, Some(true), false), TouchStep::Request);
        assert_eq!(touch_step(false, true, true, false, true, Some(true), false), TouchStep::Drop("partner_touch_request off"));
        assert_eq!(touch_step(true, false, true, false, true, Some(true), false), TouchStep::Drop("no session"));
        assert_eq!(touch_step(true, true, false, false, true, Some(true), false), TouchStep::Drop("not a grace"));
        assert_eq!(touch_step(true, true, true, true, true, Some(true), false), TouchStep::Drop("already requested"));
        assert_eq!(touch_step(true, true, true, false, false, Some(true), false), TouchStep::Wait("the player is not ready"));
        assert_eq!(touch_step(true, true, true, false, true, Some(false), false), TouchStep::Wait("its block is not loaded"));
        assert!(matches!(touch_step(true, true, true, false, true, None, false), TouchStep::Wait(_)));
        assert_eq!(touch_step(true, true, true, false, true, Some(true), true), TouchStep::Wait("another request this frame"));
        assert_eq!(entry_lit(Some(Some([0, 1, 2]))), Some(true));
        assert_eq!(entry_lit(Some(Some([10, 1, 0]))), Some(false), "+0x12 at 0: the sit test reads 0");
        assert_eq!(entry_lit(Some(None)), Some(false), "not in the list");
        assert_eq!(entry_lit(None), None);
    }
    use crate::nearby::{Near, NearWhy as Why};

    const NEAR: Near = Near { near: true, dist_m: Some(2.0), why: Why::Close };
    const FAR: Near = Near { near: false, dist_m: Some(80.0), why: Why::TooFar };

    #[test]
    fn grace_near_shows_the_banner() {
        assert!(grace_near(NEAR, true, true, false, false));
        assert_eq!(grace_banner(false, false, false, false, false, Some(grace_near(NEAR, true, true, false, false))), GraceShow::Banner);
        // Near but dead, loading, inactive or held as a spectator: not near.
        assert!(!grace_near(NEAR, false, true, false, false));
        assert!(!grace_near(NEAR, true, false, false, false));
        assert!(!grace_near(NEAR, true, true, true, false));
        assert!(!grace_near(NEAR, true, true, false, true));
    }

    #[test]
    fn grace_far_shows_the_text() {
        assert!(!grace_near(FAR, true, true, false, false));
        assert_eq!(grace_banner(false, false, false, false, false, Some(false)), GraceShow::Text);
        // Not judged (no reading of the grace or the player): our text, never nothing.
        assert_eq!(grace_banner(false, false, false, false, false, None), GraceShow::Text);
    }

    #[test]
    fn own_touch_or_own_banner_skips() {
        assert_eq!(grace_banner(true, false, false, false, false, Some(true)), GraceShow::Skip(GraceSkip::OwnTouch));
        assert_eq!(grace_banner(false, false, true, false, false, Some(false)), GraceShow::Skip(GraceSkip::OwnBanner));
    }

    #[test]
    fn a_press_just_before_the_report_waits_for_the_own_touch() {
        let ms = Duration::from_millis;
        // Build 26's Stranded Graveyard: the press 0.55 s before the report, decided 0.5 s after it -> wait.
        assert!(own_press_pending(Some(ms(1050)), ms(500)));
        let pending = own_press_pending(Some(ms(1050)), ms(500));
        assert_eq!(grace_banner(false, pending, false, false, false, Some(true)), GraceShow::Wait);
        assert_eq!(text_after(GraceShow::Wait), None);
        // A press after the report waits too.
        assert!(own_press_pending(Some(ms(200)), ms(600)));
        // The own touch 1.4 s after the press arrives in the wait: the touch skip wins over the wait.
        assert_eq!(grace_banner(true, true, false, false, false, Some(true)), GraceShow::Skip(GraceSkip::OwnTouch));
        // ... and so does the game's own row-11 banner, a light from before, an announcement.
        assert_eq!(grace_banner(false, true, true, false, false, Some(true)), GraceShow::Skip(GraceSkip::OwnBanner));
        assert_eq!(grace_banner(false, true, false, true, false, Some(true)), GraceShow::Skip(GraceSkip::LitBefore));
        assert_eq!(grace_banner(false, true, false, false, true, Some(true)), GraceShow::Skip(GraceSkip::Announced));
    }

    #[test]
    fn a_press_without_a_touch_decides_after_the_wait() {
        let ms = Duration::from_millis;
        assert!(own_press_pending(Some(ms(2700)), ms(2400)));
        // 2.5 s after the report with no own touch: decided as today.
        assert!(!own_press_pending(Some(ms(2800)), OWN_PRESS_WAIT));
        assert_eq!(grace_banner(false, false, false, false, false, Some(true)), GraceShow::Banner);
        assert_eq!(grace_banner(false, false, false, false, false, Some(false)), GraceShow::Text);
    }

    #[test]
    fn an_old_press_does_not_wait() {
        let ms = Duration::from_millis;
        // Pressed 2.5 s before the report: not this touch.
        assert!(!own_press_pending(Some(ms(3000)), ms(500)));
        // Exactly 2 s before still waits; no press kept never waits.
        assert!(own_press_pending(Some(ms(2500)), ms(500)));
        assert!(!own_press_pending(None, ms(500)));
    }

    #[test]
    fn lit_before_skips() {
        assert_eq!(grace_banner(false, false, false, true, false, Some(true)), GraceShow::Skip(GraceSkip::LitBefore));
        // On at receipt, never lit here this session: lit before.
        assert!(lit_before(true, None));
        // Lit here 16 ms ago by the partner's touch (the guest's game lights it silently): not lit before.
        assert!(!lit_before(true, Some((Duration::from_millis(16), LightSource::PartnerTouch))));
        // A script (or any non-touch) light already on here is lit before: a scripted light on both games, each
        // reported to the other, shows nothing (build 24's `already`).
        assert!(lit_before(true, Some((Duration::from_secs(10), LightSource::Other))));
        assert!(lit_before(true, Some((Duration::from_millis(30), LightSource::Other))));
        // Lit long ago: lit before. Off at receipt: never.
        assert!(lit_before(true, Some((Duration::from_secs(20), LightSource::PartnerTouch))));
        assert!(!lit_before(false, None));
        // An own touch light is "lit before" (the own touch skip covers it anyway).
        assert!(lit_before(true, Some((Duration::from_millis(100), LightSource::OwnTouch))));
    }

    #[test]
    fn a_script_light_on_both_games_shows_nothing() {
        // An event script lights grace G on both games within a second; each reports it (source Other) and each
        // receives the other's report with the flag on and its own light 'Other' under a second old.
        let lit = lit_before(true, Some((Duration::from_millis(800), LightSource::Other)));
        assert!(lit);
        assert_eq!(grace_banner(false, false, false, lit, false, Some(true)), GraceShow::Skip(GraceSkip::LitBefore));
        assert_eq!(grace_banner(false, false, false, lit, false, Some(false)), GraceShow::Skip(GraceSkip::LitBefore));
        // The partner's discovery lit here silently: still a banner for a near player.
        let lit = lit_before(true, Some((Duration::from_millis(16), LightSource::PartnerTouch)));
        assert_eq!(grace_banner(false, false, false, lit, false, Some(true)), GraceShow::Banner);
    }

    #[test]
    fn a_retry_after_a_load_or_death_is_not_shown() {
        assert!(grace_showable(true, true, false, false));
        assert!(!grace_showable(false, true, false, false), "dead since the decision");
        assert!(!grace_showable(true, true, true, false), "loading since the decision");
        assert!(!grace_showable(true, false, false, false));
        assert!(!grace_showable(true, true, false, true));
    }

    #[test]
    fn announced_once() {
        assert_eq!(grace_banner(false, false, false, false, true, Some(true)), GraceShow::Skip(GraceSkip::Announced));
        assert_eq!(grace_banner(false, false, false, false, true, Some(false)), GraceShow::Skip(GraceSkip::Announced));
    }

    #[test]
    fn a_light_by_the_partners_touch_is_sourced_and_not_reported() {
        let ms = Duration::from_millis;
        assert_eq!(light_source(None, Some(ms(16))), LightSource::PartnerTouch);
        assert_eq!(light_source(Some(ms(200)), Some(ms(16))), LightSource::OwnTouch);
        assert_eq!(light_source(None, Some(ms(2000))), LightSource::Other);
        assert_eq!(light_source(None, None), LightSource::Other);
        assert!(!reported(LightSource::PartnerTouch, true));
        assert!(reported(LightSource::PartnerTouch, false), "switch off: build 24 reports it");
        assert!(reported(LightSource::OwnTouch, true));
        assert!(reported(LightSource::Other, true));
    }

    #[test]
    fn the_added_notice_hides_only_for_the_partners_touch_or_an_announcement() {
        assert!(hide_added_notice(true, true, None));
        assert!(hide_added_notice(true, false, Some(Duration::from_secs(4))));
        assert!(!hide_added_notice(true, false, Some(Duration::from_secs(6))));
        assert!(!hide_added_notice(true, false, None), "the guest's own touch or rest keeps it");
        assert!(!hide_added_notice(false, true, Some(Duration::ZERO)));
    }

    fn at(secs: f32) -> Duration {
        Duration::from_secs_f32(secs)
    }

    #[test]
    fn boss_both_near_no_extra_banner() {
        // The game raised its own felled banner: ours is dropped whatever else holds.
        assert_eq!(boss_banner(true, false, false, false, false, true, at(2.5), true), BossShow::Drop(BossDrop::OwnBanner));
        // The game's request counts as its own felled banner only near a kill event.
        assert!(own_boss_request(4, false, Some(at(0.1))));
        assert!(!own_boss_request(4, true, Some(at(0.1))), "ours");
        assert!(!own_boss_request(4, false, Some(at(5.0))), "far from any kill");
        assert!(!own_boss_request(4, false, None));
        assert!(!own_boss_request(GRACE_ROW, false, Some(at(0.1))), "not a felled row");
    }

    #[test]
    fn another_bosss_kill_does_not_make_a_request_this_bosss_banner() {
        // A kills boss X far away; within seconds B kills boss Y in its own arena and its game raises its own felled
        // request next to its own kill event for Y. On B's game that request is not X's banner.
        let t = Instant::now();
        let x = 10_000_850;
        let y = 31_030_800;
        let events = [(x, t), (y, t + at(4.0))];
        let req_at = t + at(4.2);
        assert_eq!(kill_gap(&events, x, req_at), Some(at(4.2)));
        assert!(!own_boss_request(4, false, kill_gap(&events, x, req_at)), "Y's request is not X's banner");
        assert!(own_boss_request(4, false, kill_gap(&events, y, req_at)), "it is Y's");
        // Both fought X: the game's own request beside X's kill event is X's banner.
        assert!(own_boss_request(4, false, kill_gap(&events, x, t + at(0.1))));
        assert_eq!(kill_gap(&[], x, t), None);
    }

    #[test]
    fn boss_far_one_banner_with_the_peers_type() {
        assert!(boss_type_allowed(4));
        assert_eq!(boss_banner(false, false, false, false, false, true, at(0.5), true), BossShow::Wait(BossWait::Hold));
        assert_eq!(boss_banner(false, false, false, false, false, true, at(2.1), true), BossShow::Show);
        // The kind-68 word carries the type, entity and block.
        let who = encode_kill(4, 10_000_850, 0x0a00_0000);
        assert_eq!(decode_kill(&who), Some((4, 10_000_850, 0x0a00_0000)));
        assert_eq!(decode_kill("x|1|0"), None);
        assert_eq!(decode_kill("4|1"), None);
        // The 0x0e message: family, id, the entity and the type.
        let mut m = Vec::new();
        for w in [FAMILY, EVENT_KILL, 10_000_850, 4] {
            m.extend_from_slice(&u32::to_le_bytes(w));
        }
        assert_eq!(lua_event_full(&m), Some((FAMILY, EVENT_KILL, 10_000_850, 4)));
        assert_eq!(lua_event_full(&m[..12]), None);
    }

    #[test]
    fn boss_both_channels_one_banner() {
        let mut kills = Kills::default();
        let t = Instant::now();
        assert!(kills.first(10_010_800, t), "the 0x0e copy");
        assert!(!kills.first(10_010_800, t + at(0.2)), "kind 68 for the same entity");
        assert!(kills.first(31_030_800, t + at(0.3)), "another boss");
        assert!(kills.first(10_010_800, t + at(61.0)), "a minute later it is a new kill");
    }

    #[test]
    fn boss_waits_through_a_load() {
        assert_eq!(boss_banner(false, false, true, false, false, true, at(3.0), true), BossShow::Wait(BossWait::Load));
        assert_eq!(boss_banner(false, false, false, true, false, true, at(3.0), true), BossShow::Wait(BossWait::Cutscene));
        assert_eq!(boss_banner(false, false, false, false, true, true, at(30.0), true), BossShow::Wait(BossWait::DeathScreen));
        // Shown late, as soon as it can be seen, up to 60 s.
        assert_eq!(boss_banner(false, false, false, false, false, true, at(59.0), true), BossShow::Show);
        assert_eq!(boss_banner(false, false, true, false, false, true, at(60.0), true), BossShow::Drop(BossDrop::TooLate));
        // This game's own fight holds up to 8 s, then a far banner may still come.
        assert_eq!(boss_banner(false, true, false, false, false, true, at(5.0), true), BossShow::Wait(BossWait::Fight));
        assert_eq!(boss_banner(false, true, false, false, false, true, at(8.5), true), BossShow::Show);
    }

    #[test]
    fn boss_own_banner_late_drops_ours() {
        // Within the hold the game's own banner arrives: ours is dropped.
        assert_eq!(boss_banner(false, false, false, false, false, true, at(1.5), true), BossShow::Wait(BossWait::Hold));
        assert_eq!(boss_banner(true, false, false, false, false, true, at(1.6), true), BossShow::Drop(BossDrop::OwnBanner));
        // After ours was shown, a late own banner is a double (logged).
        let t = Instant::now();
        assert!(double_banner(t, t + at(3.0)));
        assert!(!double_banner(t + at(1.0), t), "before ours: not a double");
        assert!(!double_banner(t, t + at(11.0)));
    }

    #[test]
    fn boss_unknown_type_refused() {
        for row in [-1, 0, 5, GRACE_ROW, 0x12, 1000] {
            assert!(!boss_type_allowed(row), "{row}");
            assert_eq!(boss_banner(false, false, false, false, false, true, at(3.0), boss_type_allowed(row)), BossShow::Drop(BossDrop::RefusedType));
        }
        for row in BOSS_ROWS {
            assert!(boss_type_allowed(row));
        }
    }

    #[test]
    fn boss_slot_busy_waits() {
        assert_eq!(boss_banner(false, false, false, false, false, false, at(3.0), true), BossShow::Wait(BossWait::SlotBusy));
        assert_eq!(boss_banner(false, false, false, false, false, true, at(3.1), true), BossShow::Show);
    }
}
