//! Which time-of-day sets a guest sends to the host (docs/plans/2026-12-08/12-only-the-grace-menu-passes-time.md, PORT
//! item 154). Pure: the coop crate reads the return addresses and the clock, this module decides.
//!
//! Static map (2.7.2.0, read-only research): the game's time set `0x140644750(WorldAreaTime, h, m, s)` is reached through
//! the thunk `0x1406443A0` (it refuses while `WorldAreaTime+0x114` is set) from three places, told apart by the thunk's
//! own return address: the time controller's ApplyTime step (`CSEventWorldAreaTimeCtrl`, `0x14060F970`), the event
//! script's immediate time set (`0x140576AC0`) and FieldArea's world-ready check after a load or cutscene
//! (`0x140622A10`). One more direct call sits in the load code (`0x140AFD520`). The ApplyTime step runs both the grace's
//! pass time (talk command c1_135 -> the controller's request `0x1406103F0`, called from the talk executor) and the event
//! script's faded time set (its request `0x140610320`), so the grace menu is recognised one step earlier: by the request
//! the talk command made, for the same time, shortly before.

/// A time of day: (hour, minute, second).
pub type Hms = (u32, u32, u32);

/// Who set the time, as far as this game can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    /// A grace's "pass time" (the talk command's request, applied by the time controller).
    Menu,
    /// An event script: the immediate set, or a faded set the talk command did not ask for.
    Script,
    /// FieldArea's own time applied when the world is ready after a load or a cutscene.
    Load,
    /// Anything else (the load code's direct call, or a caller not charted): logged with its address.
    Other,
}

impl Caller {
    pub fn word(self) -> &'static str {
        match self {
            Caller::Menu => "menu",
            Caller::Script => "script",
            Caller::Load => "load",
            Caller::Other => "other",
        }
    }
}

/// The charted return addresses (image offsets) the set-time hook compares against.
#[derive(Clone, Copy, Debug)]
pub struct Sites {
    /// The thunk's call of the time set returns here.
    pub thunk_return: usize,
    /// The time controller's ApplyTime step's call of the thunk returns here.
    pub apply_return: usize,
    /// The event script's immediate set's call of the thunk returns here.
    pub script_return: usize,
    /// FieldArea's world-ready check's call of the thunk returns here.
    pub ready_return: usize,
}

/// How long a grace menu's request waits for the controller to apply it (the fade takes about a second; the
/// controller refuses a second request while one runs).
pub const MENU_WAIT_MS: u64 = 60_000;

/// Whether a grace menu request seen `age_ms` ago for `asked` matches the set now applied (`set`).
pub fn menu_request_matches(asked: Option<(u64, (u32, u32, u32))>, set: (u32, u32, u32)) -> bool {
    matches!(asked, Some((age_ms, t)) if age_ms <= MENU_WAIT_MS && t == set)
}

/// The caller of one time set: `ret` is the set's own return address, `thunk_caller` the thunk's (both image offsets;
/// the second is only meaningful when `ret` is the thunk's), `menu_request` whether a grace menu request for this time
/// is pending ([`menu_request_matches`]).
pub fn caller_of(sites: &Sites, ret: usize, thunk_caller: usize, menu_request: bool) -> Caller {
    if ret != sites.thunk_return {
        return Caller::Other;
    }
    if thunk_caller == sites.apply_return {
        if menu_request { Caller::Menu } else { Caller::Script }
    } else if thunk_caller == sites.script_return {
        Caller::Script
    } else if thunk_caller == sites.ready_return {
        Caller::Load
    } else {
        Caller::Other
    }
}

/// Whether a time set on this game goes to the host as a "pass time" request. Only a guest's; with `menu_only` (live
/// switch `pass_time_menu_only`) only its grace menu's, else every set (build 24).
pub fn forward(guest: bool, caller: Caller, menu_only: bool) -> bool {
    guest && (!menu_only || caller == Caller::Menu)
}

/// Whether the menu-only rule applies to this run: the switch is on now AND the talk command's request was hooked at
/// install (its menu evidence). With the switch off at start the request is not hooked at all (build 24's code); turning
/// the switch on later then keeps build 24's forwarding, or no grace menu pass time could ever be told apart and sent.
/// The same when the request's bytes did not match and it stayed unhooked.
pub fn menu_only_in_effect(switch: bool, request_hooked: bool) -> bool {
    switch && request_hooked
}

/// How close a request must be to the host's own clock to count as an echo of it.
pub const ECHO_SECONDS: u32 = 60;
const DAY: u32 = 24 * 3600;

fn seconds_of_day((h, m, s): (u32, u32, u32)) -> u32 {
    ((h % 24) * 3600 + (m % 60) * 60 + s % 60) % DAY
}

/// Whether a guest's request is an echo of the host's own clock: within [`ECHO_SECONDS`] of it either way, across
/// midnight too. Such a request would at best do nothing and at worst move the host's clock back.
pub fn is_echo(requested: (u32, u32, u32), host_now: (u32, u32, u32)) -> bool {
    let (a, b) = (seconds_of_day(requested), seconds_of_day(host_now));
    let d = a.abs_diff(b);
    d.min(DAY - d) <= ECHO_SECONDS
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITES: Sites = Sites { thunk_return: 0x6443b2, apply_return: 0x60f9cc, script_return: 0x576ba8, ready_return: 0x622c22 };

    #[test]
    fn only_the_menu_is_forwarded() {
        let asked = Some((1_200, (18, 0, 0)));
        let menu = caller_of(&SITES, 0x6443b2, 0x60f9cc, menu_request_matches(asked, (18, 0, 0)));
        assert_eq!(menu, Caller::Menu);
        assert!(forward(true, menu, true));
        // The same ApplyTime step without the talk command's request: an event script's faded set.
        let faded = caller_of(&SITES, 0x6443b2, 0x60f9cc, menu_request_matches(None, (10, 30, 0)));
        assert_eq!(faded, Caller::Script);
        assert!(!forward(true, faded, true));
        // A request for another time, or one too old, is not this set's.
        assert!(!menu_request_matches(asked, (12, 0, 0)));
        assert!(!menu_request_matches(Some((MENU_WAIT_MS + 1, (18, 0, 0))), (18, 0, 0)));
        assert!(menu_request_matches(Some((MENU_WAIT_MS, (18, 0, 0))), (18, 0, 0)));
        let script = caller_of(&SITES, 0x6443b2, 0x576ba8, false);
        let load = caller_of(&SITES, 0x6443b2, 0x622c22, false);
        let direct = caller_of(&SITES, 0xafd6a3, 0, true);
        let unknown = caller_of(&SITES, 0x6443b2, 0x123456, true);
        assert_eq!((script, load, direct, unknown), (Caller::Script, Caller::Load, Caller::Other, Caller::Other));
        for c in [script, load, direct, unknown] {
            assert!(!forward(true, c, true), "{c:?} is left to the game");
            assert!(forward(true, c, false), "switch off: build 24 forwards {c:?}");
        }
        // The host never forwards.
        assert!(!forward(false, Caller::Menu, true));
        assert!(!forward(false, Caller::Menu, false));
        assert_eq!([Caller::Menu, Caller::Script, Caller::Load, Caller::Other].map(Caller::word), ["menu", "script", "load", "other"]);
    }

    #[test]
    fn without_the_request_hook_every_set_is_forwarded() {
        // Switch off at start (or the request's bytes did not match): no menu evidence can come, so build 24's
        // forwarding stays even if the switch is turned on later; a grace menu pass time is never lost.
        assert!(menu_only_in_effect(true, true));
        for (switch, hooked) in [(true, false), (false, true), (false, false)] {
            assert!(!menu_only_in_effect(switch, hooked));
            let faded = caller_of(&SITES, 0x6443b2, 0x60f9cc, false);
            assert!(forward(true, faded, menu_only_in_effect(switch, hooked)));
        }
    }

    #[test]
    fn an_echo_within_60_s_is_ignored() {
        // The build 24 log: host 00:17 (08:16:05 on the shared clock), request 00:17:10.
        assert!(is_echo((0, 17, 10), (0, 17, 0)));
        assert!(is_echo((0, 17, 0), (0, 17, 10)));
        assert!(is_echo((10, 30, 0), (10, 31, 0)));
        assert!(!is_echo((10, 30, 0), (10, 31, 1)));
        // Across midnight.
        assert!(is_echo((23, 59, 30), (0, 0, 20)));
        assert!(!is_echo((23, 58, 0), (0, 0, 20)));
        // A real pass time (to night from morning) is applied.
        assert!(!is_echo((20, 0, 0), (8, 16, 5)));
        assert!(!is_echo((10, 30, 0), (0, 17, 0)));
    }
}
