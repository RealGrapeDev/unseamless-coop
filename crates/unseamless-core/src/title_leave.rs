//! docs/plans/2026-12-09b/01-quit-to-title-leaves-first.md (live switch `title_leave`, PORT item 170): a quit to the
//! title leaves the co-op session the game's own way first (pure decisions).
//!
//! Build 26's host crash: `stay_connected` drops the game's own leave at every map exit's leave call (the TestNetStep
//! destructor, caller rva 0xb07b5f), the title return too; the title then tore the still-connected session down about
//! 2.1 s later while the partner's packets still arrived, and the game's network thread called into an object being
//! destroyed. Here: the exit's start says whether the system menu asked for the title (primary, [`passes_at_cleanup`]);
//! when it does not, a suppressed leave followed by `~MoveMapStep` with no new MoveMapStep for [`FALLBACK_WAIT_MS`]
//! is a title return too (fallback, [`title_leave_due`]). Every warp keeps its suppression.

/// How long after the map exit's start (its state 0 -> 5, where the title request is read) the exit's leave call may
/// still pass as a title return. Live (build 26): the leave came 0.35 s after the start.
pub const SIGNAL_WINDOW_MS: u64 = 5_000;

/// The fallback's wait for a new MoveMapStep after the old one's destructor. Spec stop rule: never below the largest
/// logged warp gap plus 0.3 s; the logs of builds 13-26 (122 warps and death loads) hold gaps of 0.32-0.93 s, so 1.0 s
/// could cut a real load and the window is widened to 1.5 s. The title's teardown came about 2.1 s after the
/// destructor in all 3 logged quits.
pub const FALLBACK_WAIT_MS: u64 = 1_500;

/// The destructor counts for a suppressed leave only this close after it (live: 40 ms).
pub const DESTRUCTOR_AFTER_LEAVE_MS: u64 = 2_000;

/// Why this game leaves the session now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleWhy {
    /// The exit's start read the system menu's title request; its leave call was passed (the game's own leave ran).
    Signal,
    /// A suppressed leave, then `~MoveMapStep`, and no new MoveMapStep for [`FALLBACK_WAIT_MS`].
    NoNewLoad,
}

impl TitleWhy {
    /// The `leave_session_now` reason.
    pub fn why(self) -> &'static str {
        match self {
            TitleWhy::Signal => "return to title",
            TitleWhy::NoNewLoad => "title fallback",
        }
    }
}

/// The title request read at the map exit's start (pure input).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExitStart {
    /// The exit kind the in-game step wrote in this exit's first frame (`[[0x143D74F28]+0x10]+0x180`; 4 only for the
    /// system menu's request, 3 for a warp).
    pub kind_now: u32,
    /// The same field on the last in-world frame before the exit started (a 4 left from an earlier exit is stale).
    pub kind_before: u32,
    /// The system menu's request byte (`[[CSMenuMan]+8]+0x5D`, set only by the menu's own callback).
    pub menu_request: bool,
    /// GameMan's warp request (+0x10) at the exit's start.
    pub warp_requested: bool,
}

/// Whether an exit's start is a title return (pure): no warp asked, the exit kind 4, and either written in this exit
/// (not 4 before it) or the menu's request byte set.
pub fn is_title_exit(e: ExitStart) -> bool {
    !e.warp_requested && e.kind_now == 4 && (e.kind_before != 4 || e.menu_request)
}

/// Site A (the map exit's leave call): whether it passes as a title return (pure): the switch on, a title exit started
/// within [`SIGNAL_WINDOW_MS`], and not yet used by an earlier leave call.
pub fn passes_at_cleanup(switch_on: bool, title_exit_at: Option<u64>, used_at: Option<u64>, now: u64) -> bool {
    let Some(at) = title_exit_at else { return false };
    switch_on && now >= at && now - at <= SIGNAL_WINDOW_MS && used_at.is_none_or(|u| u < at)
}

/// What the per-frame decision reads (pure input; times in ms of one monotonic clock).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TitleView {
    /// Live switch `title_leave`.
    pub switch_on: bool,
    /// This game is in a game session (lobby Host or Client).
    pub in_session: bool,
    /// Site A passed a leave as a title return (the game's own leave ran then).
    pub passed_at: Option<u64>,
    /// The last leave suppressed by stay_connected (either site).
    pub suppressed_at: Option<u64>,
    /// The last `~MoveMapStep` (flag 2000 off).
    pub destructor_at: Option<u64>,
    /// The last MoveMapStep constructor (flag 2000 on).
    pub new_step_at: Option<u64>,
    /// The last leave this decision already made.
    pub handled_at: Option<u64>,
    pub now: u64,
}

/// Whether this game leaves the session now, and why (pure). Once per title return: a leave already made after the
/// event is not repeated. The fallback never acts on a warp (its new step comes within the wait) nor while the leave
/// was not suppressed.
pub fn title_leave_due(v: TitleView) -> Option<TitleWhy> {
    if !v.switch_on {
        return None;
    }
    let after_handled = |t: u64| v.handled_at.is_none_or(|h| h < t);
    if let Some(p) = v.passed_at
        && after_handled(p)
    {
        return Some(TitleWhy::Signal);
    }
    let (Some(s), Some(d)) = (v.suppressed_at, v.destructor_at) else { return None };
    let fresh = d >= s && d - s <= DESTRUCTOR_AFTER_LEAVE_MS;
    let rebuilt = v.new_step_at.is_some_and(|n| n >= d);
    let waited = v.now >= d && v.now - d >= FALLBACK_WAIT_MS;
    (v.in_session && fresh && !rebuilt && waited && after_handled(s)).then_some(TitleWhy::NoNewLoad)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exit(kind_now: u32, kind_before: u32, menu_request: bool, warp_requested: bool) -> ExitStart {
        ExitStart { kind_now, kind_before, menu_request, warp_requested }
    }

    /// The exit's start: the menu's title request writes kind 4; a warp writes 3; a 4 left from an earlier exit counts
    /// only with the menu's byte set.
    #[test]
    fn only_the_menus_request_is_a_title_exit() {
        assert!(is_title_exit(exit(4, 3, true, false)));
        assert!(is_title_exit(exit(4, 0, false, false)), "written in this exit");
        assert!(is_title_exit(exit(4, 4, true, false)), "stale 4, the menu's byte set");
        assert!(!is_title_exit(exit(4, 4, false, false)), "a stale 4 alone");
        assert!(!is_title_exit(exit(3, 0, false, true)), "a warp");
        assert!(!is_title_exit(exit(4, 0, true, true)), "a warp asked too");
        assert!(!is_title_exit(exit(2, 0, false, false)));
    }

    /// A title signal passes the exit's leave call once, inside its window, with the switch on.
    #[test]
    fn a_title_signal_leaves_at_cleanup() {
        assert!(passes_at_cleanup(true, Some(1_000), None, 1_350));
        assert!(!passes_at_cleanup(false, Some(1_000), None, 1_350), "switch off: build 26");
        assert!(!passes_at_cleanup(true, None, None, 1_350), "no title signal: a warp");
        assert!(!passes_at_cleanup(true, Some(1_000), None, 1_000 + SIGNAL_WINDOW_MS + 1), "too old");
        assert!(!passes_at_cleanup(true, Some(1_000), Some(1_340), 1_400), "used by an earlier leave call");
        assert!(passes_at_cleanup(true, Some(9_000), Some(1_340), 9_100), "a later title exit");
    }

    fn view() -> TitleView {
        TitleView { switch_on: true, in_session: true, ..TitleView::default() }
    }

    /// A warp (its new step 0.39-0.93 s after the destructor) never leaves.
    #[test]
    fn a_warp_never_leaves() {
        let warp = TitleView { suppressed_at: Some(10_000), destructor_at: Some(10_040), new_step_at: Some(10_970), now: 13_000, ..view() };
        assert_eq!(title_leave_due(warp), None);
        let early = TitleView { new_step_at: None, now: 10_040 + FALLBACK_WAIT_MS - 1, ..warp };
        assert_eq!(title_leave_due(early), None, "still inside the wait");
    }

    /// A quit with no title signal (no new step for the wait) leaves once.
    #[test]
    fn a_quit_leaves_once() {
        let quit = TitleView { suppressed_at: Some(10_000), destructor_at: Some(10_040), new_step_at: Some(4_000), now: 11_540, ..view() };
        assert_eq!(title_leave_due(quit), Some(TitleWhy::NoNewLoad));
        assert_eq!(title_leave_due(TitleView { handled_at: Some(11_540), now: 12_000, ..quit }), None, "not repeated");
        assert_eq!(title_leave_due(TitleView { in_session: false, ..quit }), None, "no session left");
        assert_eq!(title_leave_due(TitleView { destructor_at: Some(13_000), now: 15_000, ..quit }), None, "a destructor long after the leave");
        assert_eq!(title_leave_due(TitleView { suppressed_at: None, ..quit }), None, "no suppressed leave");
    }

    /// A title signal leaves at Cleanup (once), whatever the fallback's fields say; the switch off never leaves.
    #[test]
    fn a_title_signal_is_one_leave() {
        let passed = TitleView { passed_at: Some(9_230), now: 9_240, ..view() };
        assert_eq!(title_leave_due(passed), Some(TitleWhy::Signal));
        assert_eq!(title_leave_due(TitleView { handled_at: Some(9_240), now: 9_260, ..passed }), None, "already passed");
        assert_eq!(title_leave_due(TitleView { switch_on: false, ..passed }), None);
        let quit = TitleView { suppressed_at: Some(10_000), destructor_at: Some(10_040), now: 20_000, ..view() };
        assert_eq!(title_leave_due(TitleView { switch_on: false, ..quit }), None, "switch off: never");
        assert_eq!(TitleWhy::Signal.why(), "return to title");
        assert_eq!(TitleWhy::NoNewLoad.why(), "title fallback");
    }

    /// The fallback's wait keeps the stop rule: never below the largest logged warp gap (0.93 s) plus 0.3 s.
    #[test]
    fn the_fallback_wait_clears_every_logged_warp() {
        const { assert!(FALLBACK_WAIT_MS >= 930 + 300) };
        const { assert!(FALLBACK_WAIT_MS < 2_100, "before the title's teardown") };
    }
}
