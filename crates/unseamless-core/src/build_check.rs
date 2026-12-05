//! Build identity: which build of the mod this is, what a partner says about its own, and what a
//! player is told when the two differ (docs/plans/2026-12-04/05-build-identity-licence-publish.md).
//!
//! Each game publishes one short token on the co-op lobby ([`token`]): the release number the
//! publish script stamped into the DLL (`dev` for a local build), the source id, and the first 16
//! hex characters of the SHA-256 of the DLL file that is loaded. [`observe`] turns what the lobby
//! says about the partner into a [`Partner`] reading, [`verdict`] compares it with our own build,
//! and [`Delivery`] decides when the resulting text is handed to the game's message line.
//!
//! Everything here is pure: no game, no Windows, time handed in as milliseconds.

use sha2::{Digest, Sha256};

/// The longest token accepted or logged.
pub const TOKEN_MAX: usize = 96;
/// The longest on-screen text (the longest line seen drawn whole on the game's message line).
pub const NOTICE_MAX: usize = 60;
/// Readings with the control key present and no token before the partner counts as an older build.
pub const OLDER_AFTER: u32 = 5;

/// "We are the older side", without numbers.
pub const A_SHORT: &str = "Your mod is out of date. Restart the launcher.";
/// "The partner is the older side", without numbers.
pub const B_SHORT: &str = "Friend's mod is out of date. Friend must restart launcher.";
/// "The builds differ and neither is plainly older", without numbers.
pub const C_SHORT: &str = "Mod builds differ. Co-op may misbehave.";

/// One build of the mod.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    /// The release number as decimal text, or `dev` for a build that was not published.
    pub release: String,
    /// The source id, `<sha7>[-dirty]-<src8>`.
    pub id: String,
    /// The first 16 hex characters of the loaded DLL's SHA-256, or `unknown`.
    pub dll: String,
}

/// What the lobby says about the partner's build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Partner {
    /// No partner, or nothing of it has arrived yet.
    Unknown,
    /// The partner is there (its control key arrived) and publishes no token: a build from before tokens.
    Older,
    /// The partner's token, cleaned for logging ([`clean`]).
    Token(String),
}

/// Our build against the partner's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Unknown,
    Same,
    /// The builds differ; the text is what the player reads.
    Differ(String),
}

/// The id of a DLL file: the first 16 lower-case hex characters of its SHA-256.
pub fn dll_id(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// The token a game publishes: `1|<release>|<id>|<dll>` (the first field is the token format).
pub fn token(b: &Build) -> String {
    format!("1|{}|{}|{}", b.release, b.id, b.dll)
}

fn field_ok(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Read a token of format 1. `None` for anything else: too long, another field count, another format
/// number, an empty field or a character outside `[A-Za-z0-9._-]`.
pub fn parse(text: &str) -> Option<Build> {
    if text.chars().count() > TOKEN_MAX {
        return None;
    }
    let fields: Vec<&str> = text.split('|').collect();
    let [format, release, id, dll] = fields.as_slice() else { return None };
    if *format != "1" || !field_ok(release) || !field_ok(id) || !field_ok(dll) {
        return None;
    }
    Some(Build { release: (*release).to_string(), id: (*id).to_string(), dll: (*dll).to_string() })
}

/// A token as it may be written to a log: text from another PC, cut to [`TOKEN_MAX`] characters, every
/// character outside `[A-Za-z0-9._|-]` replaced by `?`.
pub fn clean(text: &str) -> String {
    text.chars()
        .take(TOKEN_MAX)
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '|' | '-') { c } else { '?' })
        .collect()
}

/// One reading of the lobby. `partner_present`: there is a partner to read at all. `token`: its build
/// token ("" when unset). `control_present`: a value the partner's game always publishes over the same
/// path has arrived, so an empty token means "does not publish one" and not "not delivered yet".
/// `absent` counts such readings in a row; the partner is [`Partner::Older`] from [`OLDER_AFTER`] on.
pub fn observe(absent: &mut u32, partner_present: bool, token: &str, control_present: bool) -> Partner {
    if !partner_present {
        *absent = 0;
        return Partner::Unknown;
    }
    if !token.is_empty() {
        *absent = 0;
        return Partner::Token(clean(token));
    }
    if control_present {
        *absent = absent.saturating_add(1);
        return if *absent >= OLDER_AFTER { Partner::Older } else { Partner::Unknown };
    }
    *absent = 0;
    Partner::Unknown
}

/// Changes of the partner's reading that one session follows ([`count_change`]).
pub const CHANGES_MAX: u32 = 12;

/// What becomes of a reading that differs from the one before it ([`count_change`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Taken as the new reading.
    Followed,
    /// Taken, and the last one that is: the session has now followed [`CHANGES_MAX`] changes.
    Last,
    /// Not taken: the reading stays what it was.
    Dropped,
}

/// Count one change of the partner's reading in a session. The token is the other PC's to set, and every
/// change costs log lines and may put a notice on screen; a build does not change while its game runs,
/// and a partner comes and goes a few times at most, so a reading that keeps changing is not followed
/// past [`CHANGES_MAX`] changes. `changes` starts at 0 with each session.
pub fn count_change(changes: &mut u32) -> Change {
    if *changes >= CHANGES_MAX {
        return Change::Dropped;
    }
    *changes += 1;
    if *changes == CHANGES_MAX { Change::Last } else { Change::Followed }
}

/// Compare our build with a reading of the partner's.
pub fn verdict(ours: &Build, partner: &Partner) -> Verdict {
    match partner {
        Partner::Unknown => Verdict::Unknown,
        Partner::Older => Verdict::Differ(notice(ours, None)),
        Partner::Token(text) => match parse(text) {
            None => {
                // A format number above ours: the partner's build is newer than this one knows about.
                let newer = text.split('|').next().and_then(number).is_some_and(|n| n > 1);
                Verdict::Differ(if newer { A_SHORT } else { C_SHORT }.to_string())
            }
            Some(theirs) => {
                let same = if ours.dll != "unknown" && theirs.dll != "unknown" {
                    ours.dll == theirs.dll
                } else {
                    ours.release == theirs.release && ours.id == theirs.id
                };
                if same { Verdict::Same } else { Verdict::Differ(notice(ours, Some(&theirs))) }
            }
        },
    }
}

/// A release number: decimal digits only.
fn number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// A long form when it is ASCII and fits the message line, else the short one.
fn fitting(long: String, short: &str) -> String {
    if long.is_ascii() && long.len() <= NOTICE_MAX { long } else { short.to_string() }
}

/// The on-screen text for two builds that differ (`theirs` is `None` for a partner that publishes no
/// token). Always ASCII and at most [`NOTICE_MAX`] characters; the numbers are release numbers, the older
/// one first, and are left out when the line would not fit.
pub fn notice(ours: &Build, theirs: Option<&Build>) -> String {
    let Some(theirs) = theirs else { return B_SHORT.to_string() };
    match (number(&ours.release), number(&theirs.release)) {
        (Some(a), Some(b)) if a < b => fitting(format!("Your mod is old ({a} vs {b}). Restart the launcher."), A_SHORT),
        (Some(a), Some(b)) if a > b => {
            fitting(format!("Friend's mod is old ({b} vs {a}). Friend: restart launcher."), B_SHORT)
        }
        _ if ours.release != theirs.release => {
            fitting(format!("Mod builds differ ({} vs {}). Co-op may misbehave.", ours.release, theirs.release), C_SHORT)
        }
        _ => C_SHORT.to_string(),
    }
}

/// A build's name in a log line: `build 18`, or `dev build`.
pub fn name(b: &Build) -> String {
    match number(&b.release) {
        Some(n) => format!("build {n}"),
        None => "dev build".to_string(),
    }
}

/// Between two tries after the game's queue refused the notice.
pub const RETRY_MS: u64 = 2_000;
/// Refusals in a row after which a showing is given up.
pub const MAX_REFUSED: u32 = 30;
/// The earliest second showing after the first.
pub const REPEAT_MIN_MS: u64 = 20_000;
/// The second showing happens after this long even without a game session.
pub const REPEAT_ANYWAY_MS: u64 = 45_000;
/// The same text is not armed again sooner than this.
pub const REARM_MS: u64 = 60_000;
/// A notice is not tried for the first time sooner than this after the first try of the one before it,
/// whatever the two texts are (and whether a "builds match" came in between).
pub const ARM_GAP_MS: u64 = 10_000;

/// The delivery of one mismatch notice to the game's message line: shown twice (the second time once a
/// game session exists, where the game's own messages cannot push it out, or after
/// [`REPEAT_ANYWAY_MS`]), retried while the queue refuses it, and replaced or cleared by later reports.
///
/// The verdicts come from what the partner's PC publishes, so how often a notice starts is limited here
/// and not by the reports: the same text at most once per [`REARM_MS`], and any two notices' first tries
/// at least [`ARM_GAP_MS`] apart (every try hands the game a text it may keep for good).
#[derive(Debug)]
pub struct Delivery {
    /// The highest session generation that reported.
    generation: u64,
    /// The notice being delivered; `None`: nothing pending.
    text: Option<String>,
    /// Showings the queue took for `text` (0 or 1 while pending).
    accepted: u8,
    first_accept_ms: u64,
    next_try_ms: u64,
    /// Refusals since the last acceptance.
    refused: u32,
    /// The text armed last (pending or finished), for [`REARM_MS`].
    last_text: Option<String>,
    last_armed_ms: u64,
    /// No notice is tried for the first time before this: the last first try plus [`ARM_GAP_MS`].
    hold_until_ms: u64,
}

/// What [`Delivery::report`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reported {
    /// From an older session generation: nothing changed.
    Ignored,
    /// A new notice is pending.
    Armed,
    /// The same notice is already being delivered.
    Pending,
    /// The same text was armed less than [`REARM_MS`] ago.
    TooSoon,
    /// The builds match now and a pending notice was dropped.
    Cleared,
    /// The builds match and nothing was pending.
    Nothing,
}

impl Default for Delivery {
    fn default() -> Self {
        Self::new()
    }
}

impl Delivery {
    pub const fn new() -> Delivery {
        Delivery {
            generation: 0,
            text: None,
            accepted: 0,
            first_accept_ms: 0,
            next_try_ms: 0,
            refused: 0,
            last_text: None,
            last_armed_ms: 0,
            hold_until_ms: 0,
        }
    }

    /// A session's verdict: `Some(text)` for builds that differ, `None` for builds that match.
    pub fn report(&mut self, generation: u64, text: Option<&str>, now_ms: u64) -> Reported {
        if generation < self.generation {
            return Reported::Ignored;
        }
        self.generation = generation;
        match text {
            Some(t) => {
                if self.text.as_deref() == Some(t) {
                    return Reported::Pending;
                }
                if self.last_text.as_deref() == Some(t) && now_ms.saturating_sub(self.last_armed_ms) < REARM_MS {
                    return Reported::TooSoon;
                }
                self.text = Some(t.to_string());
                self.accepted = 0;
                self.refused = 0;
                // At once, unless another notice was first tried less than `ARM_GAP_MS` ago: then when that
                // gap is over. A text that replaces this one meanwhile takes over the same moment.
                self.next_try_ms = now_ms.max(self.hold_until_ms);
                self.last_text = Some(t.to_string());
                self.last_armed_ms = now_ms;
                Reported::Armed
            }
            None => {
                self.last_text = None;
                self.accepted = 0;
                self.refused = 0;
                if self.text.take().is_some() { Reported::Cleared } else { Reported::Nothing }
            }
        }
    }

    /// The text to try now, if one is pending and its time has come.
    pub fn due(&self, now_ms: u64, in_game_session: bool) -> Option<&str> {
        let text = self.text.as_deref()?;
        if now_ms < self.next_try_ms {
            return None;
        }
        let since = now_ms.saturating_sub(self.first_accept_ms);
        (self.accepted == 0 || (since >= REPEAT_MIN_MS && in_game_session) || since >= REPEAT_ANYWAY_MS).then_some(text)
    }

    /// The game's queue took the notice. Returns which showing that was (1 or 2; 0: nothing was pending).
    pub fn accepted(&mut self, now_ms: u64) -> u8 {
        if self.text.is_none() {
            return 0;
        }
        self.tried(now_ms);
        self.accepted += 1;
        self.refused = 0;
        if self.accepted == 1 {
            self.first_accept_ms = now_ms;
            self.next_try_ms = now_ms;
        } else {
            self.text = None;
        }
        self.accepted
    }

    /// The game's queue refused the notice. Returns the refusals of this showing so far and whether the
    /// notice was given up ([`MAX_REFUSED`]); each showing has its own count.
    pub fn refused(&mut self, now_ms: u64) -> (u32, bool) {
        if self.text.is_none() {
            return (0, false);
        }
        self.tried(now_ms);
        self.refused += 1;
        if self.refused >= MAX_REFUSED {
            self.text = None;
            return (self.refused, true);
        }
        self.next_try_ms = now_ms.saturating_add(RETRY_MS);
        (self.refused, false)
    }

    /// The pending notice was handed to the game's queue. Its first try starts the gap before the next
    /// notice's first try; a retry or the second showing does not move it.
    fn tried(&mut self, now_ms: u64) {
        if self.accepted == 0 && self.refused == 0 {
            self.hold_until_ms = now_ms.saturating_add(ARM_GAP_MS);
        }
    }

    /// Stop delivering the pending notice. The text stays remembered, so it is not armed again within
    /// [`REARM_MS`].
    pub fn drop_pending(&mut self) {
        self.text = None;
    }

    pub fn pending(&self) -> bool {
        self.text.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(release: &str, id: &str, dll: &str) -> Build {
        Build { release: release.into(), id: id.into(), dll: dll.into() }
    }

    fn differ(v: Verdict) -> String {
        match v {
            Verdict::Differ(text) => text,
            other => panic!("expected Differ, got {other:?}"),
        }
    }

    #[test]
    fn a_token_round_trips_and_malformed_ones_are_refused() {
        let b = build("18", "b743c18-dirty-1a2b3c4d", "ba7816bf8f01cfea");
        let t = token(&b);
        assert_eq!(t, "1|18|b743c18-dirty-1a2b3c4d|ba7816bf8f01cfea");
        assert_eq!(parse(&t), Some(b));
        assert_eq!(parse("1|dev|nogit-nohash00|unknown"), Some(build("dev", "nogit-nohash00", "unknown")));
        for bad in [
            "",
            "1",
            "1|18|id",
            "1|18|id|dll|more",
            "2|18|id|dll",
            "1||id|dll",
            "1|18||dll",
            "1|18|id|",
            "1|18|i d|dll",
            "1|18|id|dll\n",
            "1|18|id|d\u{e9}ll",
            " 1|18|id|dll",
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
        let long = format!("1|18|{}|dll", "a".repeat(TOKEN_MAX));
        assert_eq!(parse(&long), None);
    }

    #[test]
    fn the_file_id_is_the_first_16_hex_of_sha256() {
        assert_eq!(dll_id(b"abc"), "ba7816bf8f01cfea");
        assert_eq!(dll_id(b"").len(), 16);
    }

    #[test]
    fn the_same_dll_is_the_same_build_whatever_else_differs() {
        let ours = build("18", "aaaaaaa-11111111", "0123456789abcdef");
        let theirs = build("dev", "bbbbbbb-dirty-22222222", "0123456789abcdef");
        assert_eq!(verdict(&ours, &Partner::Token(token(&theirs))), Verdict::Same);
    }

    #[test]
    fn an_unknown_dll_hash_falls_back_to_release_and_id() {
        let ours = build("18", "aaaaaaa-11111111", "unknown");
        let same = build("18", "aaaaaaa-11111111", "0123456789abcdef");
        assert_eq!(verdict(&ours, &Partner::Token(token(&same))), Verdict::Same);
        assert_eq!(verdict(&same, &Partner::Token(token(&ours))), Verdict::Same);
        let other_id = build("18", "ccccccc-33333333", "0123456789abcdef");
        assert_eq!(differ(verdict(&ours, &Partner::Token(token(&other_id)))), C_SHORT);
        let both_unknown = build("18", "aaaaaaa-11111111", "unknown");
        assert_eq!(verdict(&ours, &Partner::Token(token(&both_unknown))), Verdict::Same);
        let other_release = build("19", "aaaaaaa-11111111", "unknown");
        assert!(matches!(verdict(&ours, &Partner::Token(token(&other_release))), Verdict::Differ(_)));
    }

    #[test]
    fn different_dlls_differ_and_each_side_is_told_who_restarts() {
        let old = build("17", "aaaaaaa-11111111", "1111111111111111");
        let new = build("18", "bbbbbbb-22222222", "2222222222222222");
        assert_eq!(
            differ(verdict(&old, &Partner::Token(token(&new)))),
            "Your mod is old (17 vs 18). Restart the launcher."
        );
        assert_eq!(
            differ(verdict(&new, &Partner::Token(token(&old)))),
            "Friend's mod is old (17 vs 18). Friend: restart launcher."
        );
        let dev = build("dev", "ccccccc-dirty-33333333", "3333333333333333");
        assert_eq!(differ(verdict(&dev, &Partner::Token(token(&new)))), "Mod builds differ (dev vs 18). Co-op may misbehave.");
        assert_eq!(differ(verdict(&new, &Partner::Token(token(&dev)))), "Mod builds differ (18 vs dev). Co-op may misbehave.");
        // The same release number (or two local builds) with different files.
        let twin = build("18", "bbbbbbb-22222222", "4444444444444444");
        assert_eq!(differ(verdict(&new, &Partner::Token(token(&twin)))), C_SHORT);
        let dev2 = build("dev", "ddddddd-44444444", "5555555555555555");
        assert_eq!(differ(verdict(&dev, &Partner::Token(token(&dev2)))), C_SHORT);
        // A partner from before tokens.
        assert_eq!(differ(verdict(&new, &Partner::Older)), B_SHORT);
        assert_eq!(verdict(&new, &Partner::Unknown), Verdict::Unknown);
    }

    #[test]
    fn a_newer_token_format_reads_as_our_build_being_older() {
        let ours = build("18", "aaaaaaa-11111111", "1111111111111111");
        assert_eq!(differ(verdict(&ours, &Partner::Token("2|19|x|y|z".into()))), A_SHORT);
        assert_eq!(differ(verdict(&ours, &Partner::Token("7|whatever".into()))), A_SHORT);
        // Not a newer format: plain rubbish, or format 1 with a bad field.
        assert_eq!(differ(verdict(&ours, &Partner::Token("hello".into()))), C_SHORT);
        assert_eq!(differ(verdict(&ours, &Partner::Token("1|19|x".into()))), C_SHORT);
        assert_eq!(differ(verdict(&ours, &Partner::Token("0|19|x|y".into()))), C_SHORT);
        assert_eq!(differ(verdict(&ours, &Partner::Token("?|19|x|y".into()))), C_SHORT);
    }

    #[test]
    fn no_token_is_an_older_build_only_after_5_readings_with_the_control_key() {
        let mut absent = 0;
        for _ in 0..OLDER_AFTER - 1 {
            assert_eq!(observe(&mut absent, true, "", true), Partner::Unknown);
        }
        assert_eq!(observe(&mut absent, true, "", true), Partner::Older);
        assert_eq!(observe(&mut absent, true, "", true), Partner::Older);
        // One reading without the control key starts the count again.
        assert_eq!(observe(&mut absent, true, "", false), Partner::Unknown);
        assert_eq!(absent, 0);
        assert_eq!(observe(&mut absent, true, "", true), Partner::Unknown);
        // A token ends it at once.
        assert_eq!(observe(&mut absent, true, "1|18|a|b", true), Partner::Token("1|18|a|b".into()));
        assert_eq!(absent, 0);
    }

    #[test]
    fn no_token_and_no_control_key_stays_unknown() {
        let mut absent = 0;
        for _ in 0..100 {
            assert_eq!(observe(&mut absent, true, "", false), Partner::Unknown);
        }
        assert_eq!(absent, 0);
        let ours = build("18", "aaaaaaa-11111111", "1111111111111111");
        assert_eq!(verdict(&ours, &Partner::Unknown), Verdict::Unknown);
    }

    #[test]
    fn a_partner_who_leaves_and_returns_is_judged_again() {
        let ours = build("18", "bbbbbbb-22222222", "2222222222222222");
        let old = token(&build("17", "aaaaaaa-11111111", "1111111111111111"));
        let mut absent = 0;
        let first = observe(&mut absent, true, &old, true);
        assert!(matches!(verdict(&ours, &first), Verdict::Differ(_)));
        // The partner left to restart its launcher: no member in the lobby.
        let gone = observe(&mut absent, false, "", false);
        assert_eq!(gone, Partner::Unknown);
        assert_ne!(gone, first);
        // Back on our build.
        let back = observe(&mut absent, true, &token(&ours), true);
        assert_ne!(back, gone);
        assert_eq!(verdict(&ours, &back), Verdict::Same);
    }

    #[test]
    fn every_notice_is_ascii_and_at_most_60_characters() {
        let releases =
            ["1", "17", "18", "99", "100", "999", "1000", "123456789012345678", "999999999999999999", "dev", "odd.name_x"];
        let mut texts = vec![A_SHORT.to_string(), B_SHORT.to_string(), C_SHORT.to_string()];
        for a in releases {
            let ours = build(a, "aaaaaaa-11111111", "1111111111111111");
            texts.push(notice(&ours, None));
            for b in releases {
                let theirs = build(b, "bbbbbbb-22222222", "2222222222222222");
                texts.push(notice(&ours, Some(&theirs)));
                texts.push(differ(verdict(&ours, &Partner::Token(token(&theirs)))));
            }
            texts.push(differ(verdict(&ours, &Partner::Older)));
            texts.push(differ(verdict(&ours, &Partner::Token("9|future".into()))));
            texts.push(differ(verdict(&ours, &Partner::Token("rubbish \u{e9}\n".into()))));
        }
        // A release string that is not ASCII can only come from a caller's own `Build`: still short and ASCII.
        texts.push(notice(&build("d\u{e9}v", "a", "b"), Some(&build("18", "c", "d"))));
        for text in &texts {
            assert!(text.is_ascii(), "{text:?}");
            assert!(text.len() <= NOTICE_MAX, "{} characters: {text:?}", text.len());
            assert!(!text.is_empty());
        }
        // The numbers are printed where they fit and dropped where they do not.
        let b = |r: &str| build(r, "i", r);
        assert_eq!(notice(&b("1"), Some(&b("2"))), "Your mod is old (1 vs 2). Restart the launcher.");
        assert_eq!(notice(&b("100"), Some(&b("99"))), "Friend's mod is old (99 vs 100). Friend: restart launcher.");
        assert_eq!(notice(&b("1000"), Some(&b("999"))), "Friend's mod is old (999 vs 1000). Friend: restart launcher.");
        assert_eq!(notice(&b("123456789012345678"), Some(&b("999999999999999999"))), A_SHORT);
        assert_eq!(notice(&b("999999999999999999"), Some(&b("123456789012345678"))), B_SHORT);
        assert_eq!(notice(&b("dev"), Some(&b("123456789012345678"))), C_SHORT);
        assert_eq!(notice(&b("dev"), Some(&b("dev"))), C_SHORT);
        assert_eq!(name(&b("18")), "build 18");
        assert_eq!(name(&b("dev")), "dev build");
    }

    #[test]
    fn a_partner_token_is_cleaned_before_it_is_logged() {
        assert_eq!(clean("1|18|abc-1.2_x|def"), "1|18|abc-1.2_x|def");
        assert_eq!(clean("1|18\n|a b|\u{e9}\u{1f600}\r"), "1|18?|a?b|???");
        let long = "x".repeat(500);
        assert_eq!(clean(&long).len(), TOKEN_MAX);
        let wide = "\u{e9}".repeat(500);
        assert_eq!(clean(&wide), "?".repeat(TOKEN_MAX));
        // What `observe` hands on is already clean.
        let mut absent = 0;
        assert_eq!(observe(&mut absent, true, "1|18\n|<script>", true), Partner::Token("1|18?|?script?".into()));
    }

    #[test]
    fn a_refused_notice_is_retried_every_2_s_and_given_up_after_30_tries() {
        let mut d = Delivery::new();
        assert_eq!(d.report(1, Some(C_SHORT), 1_000), Reported::Armed);
        assert!(d.pending());
        let mut now = 1_000;
        for n in 1..MAX_REFUSED {
            assert_eq!(d.due(now, false), Some(C_SHORT), "try {n}");
            assert_eq!(d.refused(now), (n, false));
            assert_eq!(d.due(now + RETRY_MS - 1, false), None);
            now += RETRY_MS;
        }
        assert_eq!(d.due(now, false), Some(C_SHORT));
        assert_eq!(d.refused(now), (MAX_REFUSED, true));
        assert!(!d.pending());
        assert_eq!(d.due(now + 1_000_000, true), None);
        assert_eq!(d.refused(now), (0, false));
        assert_eq!(d.accepted(now), 0);
    }

    #[test]
    fn an_accepted_notice_is_shown_again_in_a_game_session_or_after_45_s() {
        // In a game session: the second showing comes 20 s after the first.
        let mut d = Delivery::new();
        d.report(1, Some(B_SHORT), 0);
        assert_eq!(d.due(500, false), Some(B_SHORT));
        assert_eq!(d.accepted(500), 1);
        assert!(d.pending());
        assert_eq!(d.due(500 + REPEAT_MIN_MS - 1, true), None);
        assert_eq!(d.due(500 + REPEAT_MIN_MS, false), None);
        assert_eq!(d.due(500 + REPEAT_MIN_MS, true), Some(B_SHORT));
        // A refusal of the second showing has its own count.
        assert_eq!(d.refused(500 + REPEAT_MIN_MS), (1, false));
        assert_eq!(d.due(500 + REPEAT_MIN_MS + RETRY_MS - 1, true), None);
        assert_eq!(d.due(500 + REPEAT_MIN_MS + RETRY_MS, true), Some(B_SHORT));
        assert_eq!(d.accepted(500 + REPEAT_MIN_MS + RETRY_MS), 2);
        assert!(!d.pending());
        assert_eq!(d.due(u64::MAX, true), None);

        // Without a game session: after 45 s.
        let mut d = Delivery::new();
        d.report(1, Some(B_SHORT), 0);
        assert_eq!(d.accepted(100), 1);
        assert_eq!(d.due(100 + REPEAT_ANYWAY_MS - 1, false), None);
        assert_eq!(d.due(100 + REPEAT_ANYWAY_MS, false), Some(B_SHORT));
        assert_eq!(d.accepted(100 + REPEAT_ANYWAY_MS), 2);
        assert!(!d.pending());
    }

    #[test]
    fn the_same_text_is_not_armed_again_within_60_s() {
        let mut d = Delivery::new();
        assert_eq!(d.report(1, Some(C_SHORT), 10_000), Reported::Armed);
        assert_eq!(d.report(1, Some(C_SHORT), 11_000), Reported::Pending);
        assert_eq!(d.accepted(11_000), 1);
        assert_eq!(d.accepted(60_000), 2);
        // Finished; the next session reports the same mismatch.
        assert_eq!(d.report(2, Some(C_SHORT), 10_000 + REARM_MS - 1), Reported::TooSoon);
        assert!(!d.pending());
        assert_eq!(d.report(2, Some(C_SHORT), 10_000 + REARM_MS), Reported::Armed);
        assert!(d.pending());
        // Dropped (the switch is off): remembered all the same.
        d.drop_pending();
        assert_eq!(d.report(2, Some(C_SHORT), 10_000 + REARM_MS + 5), Reported::TooSoon);
        assert!(!d.pending());
    }

    #[test]
    fn a_match_clears_a_pending_notice() {
        let mut d = Delivery::new();
        assert_eq!(d.report(1, None, 0), Reported::Nothing);
        assert_eq!(d.report(1, Some(B_SHORT), 1_000), Reported::Armed);
        assert_eq!(d.accepted(1_000), 1);
        assert_eq!(d.report(1, None, 2_000), Reported::Cleared);
        assert!(!d.pending());
        assert_eq!(d.due(u64::MAX, true), None);
        assert_eq!(d.report(1, None, 2_500), Reported::Nothing);
        // The same text can be armed again at once (no 60 s wait), and starts from its first showing; its
        // first try comes when 10 s have passed since the first try of the notice before it.
        assert_eq!(d.report(1, Some(B_SHORT), 3_000), Reported::Armed);
        assert!(d.pending());
        assert_eq!(d.due(3_000, false), None);
        assert_eq!(d.due(1_000 + ARM_GAP_MS - 1, true), None);
        assert_eq!(d.due(1_000 + ARM_GAP_MS, false), Some(B_SHORT));
        assert_eq!(d.accepted(1_000 + ARM_GAP_MS), 1);
        // A match and the same text again, more than 10 s after that try: due at once.
        assert_eq!(d.report(1, None, 30_000), Reported::Cleared);
        assert_eq!(d.report(1, Some(B_SHORT), 31_000), Reported::Armed);
        assert_eq!(d.due(31_000, false), Some(B_SHORT));
        assert_eq!(d.accepted(31_000), 1);
    }

    #[test]
    fn a_different_text_replaces_a_pending_notice() {
        let mut d = Delivery::new();
        assert_eq!(d.report(1, Some(B_SHORT), 0), Reported::Armed);
        assert_eq!(d.accepted(0), 1);
        assert_eq!(d.refused(REPEAT_ANYWAY_MS), (1, false));
        assert_eq!(d.report(1, Some(A_SHORT), REPEAT_ANYWAY_MS), Reported::Armed);
        // The new text starts over: due at once, two showings of its own.
        assert_eq!(d.due(REPEAT_ANYWAY_MS, false), Some(A_SHORT));
        assert_eq!(d.accepted(REPEAT_ANYWAY_MS), 1);
        assert!(d.pending());
    }

    /// One minute of reports, one a second, with the game thread looking every 100 ms: how often a text was
    /// due (each time is one `show`), and at which milliseconds.
    fn flood(report: impl Fn(u64) -> Option<&'static str>, queue_takes_it: bool) -> Vec<u64> {
        let mut d = Delivery::new();
        let mut shown = Vec::new();
        for now in (0..60_000u64).step_by(100) {
            if now.is_multiple_of(1_000) {
                d.report(1, report(now / 1_000), now);
            }
            if d.due(now, true).is_some() {
                shown.push(now);
                if queue_takes_it {
                    d.accepted(now);
                } else {
                    d.refused(now);
                }
            }
        }
        shown
    }

    #[test]
    fn texts_that_keep_changing_start_a_notice_at_most_every_10_s() {
        let every_10_s: Vec<u64> = (0..6).map(|n| n * ARM_GAP_MS).collect();
        // Two texts in turn, a new one every second (a partner that rewrites its token).
        let two_texts = |second: u64| Some(if second.is_multiple_of(2) { A_SHORT } else { B_SHORT });
        assert_eq!(flood(two_texts, true), every_10_s);
        // The same when the game's queue refuses every try: the retry of a text that is gone is not made.
        assert_eq!(flood(two_texts, false), every_10_s);
        // "Differ" and "match" in turn: every match forgets the text, so the 60 s rule alone would not hold.
        let on_and_off = |second: u64| second.is_multiple_of(2).then_some(C_SHORT);
        assert_eq!(flood(on_and_off, true), every_10_s);
        assert_eq!(flood(on_and_off, false), every_10_s);
        // One text that stays is not slowed down: both showings, 20 s apart in a game session.
        assert_eq!(flood(|_| Some(C_SHORT), true), [0, REPEAT_MIN_MS]);

        // The gap counts from a notice's first try, not from its retries or its second showing.
        let mut d = Delivery::new();
        assert_eq!(d.report(1, Some(A_SHORT), 0), Reported::Armed);
        assert_eq!(d.refused(0), (1, false));
        assert_eq!(d.refused(RETRY_MS), (2, false));
        assert_eq!(d.accepted(2 * RETRY_MS), 1);
        assert_eq!(d.report(1, Some(B_SHORT), 5_000), Reported::Armed);
        assert_eq!(d.due(ARM_GAP_MS - 1, true), None);
        assert_eq!(d.due(ARM_GAP_MS, true), Some(B_SHORT));
        // A text that replaces one still waiting takes over its moment; nothing is pushed further out.
        assert_eq!(d.report(1, Some(C_SHORT), 9_000), Reported::Armed);
        assert_eq!(d.due(ARM_GAP_MS, true), Some(C_SHORT));
        // A notice that was never tried (no gameplay, say) holds nothing back.
        let mut d = Delivery::new();
        assert_eq!(d.report(1, Some(A_SHORT), 0), Reported::Armed);
        assert_eq!(d.report(1, Some(B_SHORT), 1_000), Reported::Armed);
        assert_eq!(d.due(1_000, false), Some(B_SHORT));
    }

    #[test]
    fn a_reading_that_keeps_changing_is_followed_12_times() {
        let mut changes = 0;
        for n in 1..CHANGES_MAX {
            assert_eq!(count_change(&mut changes), Change::Followed, "change {n}");
        }
        assert_eq!(count_change(&mut changes), Change::Last);
        for _ in 0..1_000 {
            assert_eq!(count_change(&mut changes), Change::Dropped);
        }
        assert_eq!(changes, CHANGES_MAX);
        // A new session counts from 0 again.
        let mut changes = 0;
        assert_eq!(count_change(&mut changes), Change::Followed);
    }

    #[test]
    fn an_older_generation_cannot_touch_the_notice() {
        let mut d = Delivery::new();
        assert_eq!(d.report(5, Some(B_SHORT), 0), Reported::Armed);
        assert_eq!(d.report(4, None, 100), Reported::Ignored);
        assert!(d.pending());
        assert_eq!(d.report(4, Some(A_SHORT), 100), Reported::Ignored);
        assert_eq!(d.due(100, false), Some(B_SHORT));
        // The same and a newer generation are heard.
        assert_eq!(d.report(5, Some(B_SHORT), 200), Reported::Pending);
        assert_eq!(d.report(6, None, 300), Reported::Cleared);
        assert_eq!(d.report(5, Some(A_SHORT), 400), Reported::Ignored);
        assert!(!d.pending());
    }
}
