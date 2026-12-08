//! The privacy scrubber: what turns a log line into one that may leave the PC
//! (docs/plans/2026-12-04/03-log-privacy.md).
//!
//! A line that leaves a player's PC must not carry a raw Steam ID in any printed form (decimal, hex,
//! a byte dump), a user folder name, a secret (co-op password, log channel link, lobby token) or one of
//! the old reversible tags (`peer-` + 8 hex). A player stays one recognisable tag (`peer-k` + 8 hex,
//! [`crate::diagnostics::peer_tag`]).
//!
//! Three things live here:
//! - [`Scrubber`]: the rules. Byte-wise only: every token a rule looks for is ASCII, every other byte
//!   is copied, so a cut never falls inside a character and no index is carried between two copies of
//!   a line.
//! - Containment ([`contained_line_bytes`], [`contained_text`]): the only entry points a log sink uses.
//!   A panic inside the rules costs that one line, never the sink.
//! - [`objection`]: an independent, deliberately broader check of a finished line, used by the launcher
//!   before it sends anything and by the release tool. It shares nothing with the rules but
//!   [`is_steam_id`].
//!
//! Nothing in this module logs: it runs inside the log sinks.
//!
//! The code below matches the profile folder shape piece by piece (drive, separator, folder word) and
//! never holds that shape as one literal text: the release tool searches the shipped files for it.

use std::borrow::Cow;
use std::cell::Cell;
use std::io::{self, BufRead, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{OnceLock, RwLock};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::diagnostics::{peer_tag, peer_tag_with, tag_from_low32, tag_key};

/// The longest line the scrubber looks at. A longer one is replaced by a placeholder, never cut: a cut
/// could split an id over two pieces. (The longest line in 931,965 real ones had 723 bytes.)
pub const MAX_LINE: usize = 64 * 1024;

/// What an id (or an old tag) is replaced by.
#[derive(Clone, Copy)]
pub enum Tags {
    /// The process key of [`crate::diagnostics::peer_tag`] (the DLL: set from the co-op password).
    Global,
    /// A key of the caller's (the launcher and the scrub tool, from the password they read).
    Key([u8; 32]),
    /// No key: the fixed text `<steam-id>`. Never prints a tag.
    Mask,
}

/// How often each family of rules changed something.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hits {
    /// Decimal ids (I1).
    pub dec: u32,
    /// Hex ids, with or without `0x` (I2, I3).
    pub hex: u32,
    /// Ids in byte dumps (B1, B2).
    pub bytes: u32,
    /// Old-shape tags (T1).
    pub old_tags: u32,
    /// User folders (P1-P3).
    pub paths: u32,
    /// Secrets (S1-S3).
    pub secrets: u32,
    /// Character names (N1; docs/plans/2026-12-07b/04-session-side-fixes.md item 4): only the scrubbers of what
    /// leaves the PC know any (an upload, a forwarded line); the run log on the PC keeps them.
    pub names: u32,
}

impl Hits {
    /// Raw ids in any form.
    pub fn ids(&self) -> u32 {
        self.dec.saturating_add(self.hex).saturating_add(self.bytes)
    }

    pub fn total(&self) -> u32 {
        self.ids()
            .saturating_add(self.old_tags)
            .saturating_add(self.paths)
            .saturating_add(self.secrets)
            .saturating_add(self.names)
    }

    pub fn add(&mut self, other: &Hits) {
        self.dec = self.dec.saturating_add(other.dec);
        self.hex = self.hex.saturating_add(other.hex);
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.old_tags = self.old_tags.saturating_add(other.old_tags);
        self.paths = self.paths.saturating_add(other.paths);
        self.secrets = self.secrets.saturating_add(other.secrets);
        self.names = self.names.saturating_add(other.names);
    }
}

/// Whether a 64-bit value is the Steam ID of an individual account: the upper half is the constant
/// `0x0110_0001` (universe 1, type 1, instance 1), the lower half the account number. In decimal such
/// a value always has 17 digits.
pub fn is_steam_id(value: u64) -> bool {
    value >> 32 == 0x0110_0001
}

/// The rules, with what this PC knows (its own profile folders) and what it must hide (a secret
/// literal). Built once per sink; scrubbing takes `&self`.
pub struct Scrubber {
    /// Normalised profile folder (ASCII lower case, `\` for every separator run, no trailing
    /// separator) and what it becomes; longest first.
    paths: Vec<(Vec<u8>, &'static str)>,
    /// A secret as given, and what it becomes.
    secrets: Vec<(Vec<u8>, &'static str)>,
    /// Character names (N1, [`Scrubber::add_character_name`]) and their tags; longest first.
    names: Vec<(Vec<u8>, Vec<u8>)>,
    tags: Tags,
    /// A line containing this panics (the containment test).
    #[cfg(test)]
    panic_on: Option<&'static [u8]>,
}

impl Scrubber {
    /// The shape rules alone: no folder of this PC, no secret literal.
    pub fn shapes(tags: Tags) -> Self {
        Self {
            paths: Vec::new(),
            secrets: Vec::new(),
            names: Vec::new(),
            tags,
            #[cfg(test)]
            panic_on: None,
        }
    }

    /// The shape rules plus one path literal per `(replacement, value)`. A value is used when, after
    /// its trailing separators are cut, it has at least 6 bytes, contains a separator and is not a bare
    /// drive root.
    pub fn with_env_values(tags: Tags, values: &[(&'static str, &str)]) -> Self {
        let mut scrubber = Self::shapes(tags);
        for (replacement, value) in values {
            let Some(literal) = normalised_literal(value) else { continue };
            if scrubber.paths.iter().any(|(have, _)| *have == literal) {
                continue;
            }
            scrubber.paths.push((literal, replacement));
        }
        // Longest first, so the roaming folder wins over the profile folder it lies in.
        scrubber.paths.sort_by_key(|(literal, _)| std::cmp::Reverse(literal.len()));
        scrubber
    }

    /// The shape rules plus this process's own profile folders. A variable that is missing or not
    /// Unicode is left out (the shape rules still apply).
    pub fn from_env(tags: Tags) -> Self {
        let var = |name: &str| std::env::var(name).ok();
        let home = match (var("HOMEDRIVE"), var("HOMEPATH")) {
            (Some(drive), Some(path)) => Some(format!("{drive}{path}")),
            _ => None,
        };
        let found = [
            ("%APPDATA%", var("APPDATA")),
            ("%LOCALAPPDATA%", var("LOCALAPPDATA")),
            ("%USERPROFILE%", var("USERPROFILE")),
            ("%USERPROFILE%", home),
        ];
        let values: Vec<(&'static str, &str)> =
            found.iter().filter_map(|(replacement, value)| value.as_deref().map(|v| (*replacement, v))).collect();
        Self::with_env_values(tags, &values)
    }

    /// One more text that must never be printed (the lobby token: random looking, so its replacement
    /// tells a reader nothing). An empty value is ignored.
    pub fn add_secret_literal(&mut self, value: &str, replacement: &'static str) {
        if value.is_empty() || self.secrets.iter().any(|(have, _)| have == value.as_bytes()) {
            return;
        }
        self.secrets.push((value.as_bytes().to_vec(), replacement));
    }

    /// One character name this scrubber masks (N1): a whole-word match becomes `char-` and 8 hex digits, keyed like
    /// the player tags (the fixed text `<character>` without a key). For the scrubbers of what leaves the PC only (the
    /// launcher's upload); the DLL's file sink never gets one. False for a name [`usable_name`] refuses or one it has.
    pub fn add_character_name(&mut self, name: &str) -> bool {
        let Some(name) = usable_name(name) else { return false };
        if self.names.iter().any(|(have, _)| have == name.as_bytes()) {
            return false;
        }
        let tag = name_tag(&self.tags, name.as_bytes());
        self.names.push((name.as_bytes().to_vec(), tag));
        self.names.sort_by_key(|(literal, _)| std::cmp::Reverse(literal.len()));
        true
    }

    /// How many character names the scrubber masks.
    pub fn name_count(&self) -> usize {
        self.names.len()
    }

    /// How many profile folders of this PC the scrubber knows.
    pub fn literal_count(&self) -> usize {
        self.paths.len()
    }

    /// Scrub one line (without its terminator) and append the result to `out`.
    pub fn line_bytes(&self, line: &[u8], out: &mut Vec<u8>, hits: &mut Hits) {
        match self.scrubbed(line, hits) {
            Some(changed) => out.extend_from_slice(&changed),
            None => out.extend_from_slice(line),
        }
    }

    /// Scrub one line of text; borrowed when nothing changed.
    pub fn line<'a>(&self, line: &'a str, hits: &mut Hits) -> Cow<'a, str> {
        match self.scrubbed(line.as_bytes(), hits) {
            Some(changed) => Cow::Owned(into_string(changed)),
            None => Cow::Borrowed(line),
        }
    }

    /// Scrub a text line by line (at `\n`; a `\r` before it stays outside the scrub).
    pub fn text(&self, text: &str, hits: &mut Hits) -> String {
        let mut out = Vec::with_capacity(text.len() + 16);
        for piece in text.split_inclusive('\n') {
            let (body, terminator) = split_terminator(piece.as_bytes());
            self.line_bytes(body, &mut out, hits);
            out.extend_from_slice(terminator);
        }
        into_string(out)
    }

    /// All rules in their order, each over the output of the one before. `None`: nothing changed.
    fn scrubbed(&self, line: &[u8], hits: &mut Hits) -> Option<Vec<u8>> {
        #[cfg(test)]
        if let Some(marker) = self.panic_on
            && find(line, marker, 0).is_some()
        {
            panic!("the scrubber's test panic");
        }
        // One look at the line says which rules can match at all; the others are skipped (most lines
        // of a log hold nothing, and this runs for every one of them). What a rule writes holds no
        // other rule's trigger, so what the line as it came in rules out stays ruled out.
        let seen = Seen::of(line);
        let passes: [(bool, Pass); 11] = [
            (seen.equals, Scrubber::pass_secret_key),
            (seen.slash, Scrubber::pass_webhook),
            (!self.secrets.is_empty(), Scrubber::pass_secret_literals),
            (seen.slash || seen.backslash, Scrubber::pass_env_literals),
            (seen.slash || seen.backslash, Scrubber::pass_users),
            (seen.slash || seen.backslash, Scrubber::pass_home),
            (seen.digits >= 17, Scrubber::pass_decimal),
            (seen.word >= 15, Scrubber::pass_hex),
            (seen.word_of_two >= 5, Scrubber::pass_byte_dumps),
            (seen.dash, Scrubber::pass_old_tags),
            // Last: a tag it writes (`char-` and hex) is no other rule's trigger.
            (!self.names.is_empty(), Scrubber::pass_names),
        ];
        let mut current: Option<Vec<u8>> = None;
        for (may_match, pass) in passes {
            if !may_match {
                continue;
            }
            let next = pass(self, current.as_deref().unwrap_or(line), hits);
            if next.is_some() {
                current = next;
            }
        }
        current
    }

    fn tag(&self, id: u64) -> Vec<u8> {
        match &self.tags {
            Tags::Global => peer_tag(id).into_bytes(),
            Tags::Key(key) => peer_tag_with(key, id).into_bytes(),
            Tags::Mask => MASKED_ID.to_vec(),
        }
    }

    fn tag_of_old(&self, low: u32) -> Vec<u8> {
        match &self.tags {
            Tags::Global => tag_from_low32(tag_key(), low).into_bytes(),
            Tags::Key(key) => tag_from_low32(key, low).into_bytes(),
            Tags::Mask => MASKED_ID.to_vec(),
        }
    }

    /// S1: `<name ending in password/passwd/webhook/token/secret> = <anything>`: the value goes.
    fn pass_secret_key(&self, s: &[u8], hits: &mut Hits) -> Option<Vec<u8>> {
        // From each `=` backwards: spaces or tabs, then the name that ends there.
        for eq in 0..s.len() {
            if s[eq] != b'=' || s.get(eq + 1) == Some(&b'=') {
                continue;
            }
            let mut end = eq;
            while end > 0 && (s[end - 1] == b' ' || s[end - 1] == b'\t') {
                end -= 1;
            }
            let mut start = end;
            while start > 0 && is_ident(s[start - 1]) {
                start -= 1;
            }
            if !secret_suffix(&s[start..end]) {
                continue;
            }
            // The first such key of the line is the only one looked at.
            let rest = s[eq + 1..].trim_ascii();
            if rest.is_empty() || rest == b"\"\"" || rest == b"''" || rest == REDACTED || rest == b"\"<redacted>\"" {
                return None;
            }
            let mut out = Vec::with_capacity(eq + 1 + 1 + REDACTED.len());
            out.extend_from_slice(&s[..=eq]);
            out.push(b' ');
            out.extend_from_slice(REDACTED);
            hits.secrets += 1;
            return Some(out);
        }
        None
    }

    /// S2: what follows `/api/webhooks/` (the channel's number and its token) goes.
    fn pass_webhook(&self, s: &[u8], hits: &mut Hits) -> Option<Vec<u8>> {
        const NEEDLE: &[u8] = b"/api/webhooks/";
        let mut edits: Vec<Edit> = Vec::new();
        let mut from = 0;
        while let Some(at) = find_folded(s, NEEDLE, from) {
            let start = at + NEEDLE.len();
            let mut end = start;
            while end < s.len() && s[end].is_ascii_digit() {
                end += 1;
            }
            if end > start {
                if end < s.len() && s[end] == b'/' {
                    end += 1;
                    while end < s.len() && (s[end].is_ascii_alphanumeric() || s[end] == b'_' || s[end] == b'-') {
                        end += 1;
                    }
                }
                edits.push((start, end, REDACTED.to_vec()));
                hits.secrets += 1;
            }
            from = end.max(start);
        }
        applied(s, &edits)
    }

    /// S3: a secret literal that no hex digit touches on either side.
    fn pass_secret_literals(&self, s: &[u8], hits: &mut Hits) -> Option<Vec<u8>> {
        let mut current: Option<Vec<u8>> = None;
        for (literal, replacement) in &self.secrets {
            let line = current.as_deref().unwrap_or(s);
            let mut edits: Vec<Edit> = Vec::new();
            let mut from = 0;
            while let Some(at) = find(line, literal, from) {
                let end = at + literal.len();
                let before = at > 0 && line[at - 1].is_ascii_hexdigit();
                let after = end < line.len() && line[end].is_ascii_hexdigit();
                if before || after {
                    from = at + 1;
                    continue;
                }
                edits.push((at, end, replacement.as_bytes().to_vec()));
                hits.secrets += 1;
                from = end;
            }
            if let Some(next) = applied(line, &edits) {
                current = Some(next);
            }
        }
        current
    }

    /// P1: one of this PC's own profile folders, whatever its case and separators.
    fn pass_env_literals(&self, s: &[u8], hits: &mut Hits) -> Option<Vec<u8>> {
        if self.paths.is_empty() || !s.iter().any(|b| is_sep(*b)) {
            return None;
        }
        let mut edits: Vec<Edit> = Vec::new();
        let mut i = 0;
        while i < s.len() {
            let found = self.paths.iter().find_map(|(literal, replacement)| {
                literal_end(s, i, literal).map(|end| (end, *replacement))
            });
            match found {
                Some((end, replacement)) if end > i => {
                    edits.push((i, end, replacement.as_bytes().to_vec()));
                    hits.paths += 1;
                    i = end;
                }
                _ => i += 1,
            }
        }
        applied(s, &edits)
    }

    /// P2: the folder under a drive's (or a share's) `Users` folder.
    fn pass_users(&self, s: &[u8], hits: &mut Hits) -> Option<Vec<u8>> {
        let mut edits: Vec<Edit> = Vec::new();
        let mut from = 0;
        while let Some(word) = find_folded(s, b"users", from) {
            from = word + 1;
            if word == 0 || !is_sep(s[word - 1]) {
                continue;
            }
            let mut seps = word - 1;
            while seps > 0 && is_sep(s[seps - 1]) {
                seps -= 1;
            }
            let after = word + 5;
            if after >= s.len() || !is_sep(s[after]) {
                continue;
            }
            let seg = skip_seps(s, after);
            if !(drive_before(s, seps) || share_before(s, seps)) {
                continue;
            }
            let end = seg_end(s, seg);
            if end == seg || kept_name(&s[seg..end]) {
                continue;
            }
            edits.push((seg, end, MASKED_USER.to_vec()));
            hits.paths += 1;
            from = end;
        }
        applied(s, &edits)
    }

    /// P3: the folder under a Linux home (`/home`, `/var/home`, `/run/media`, `/media`), also behind
    /// a drive letter (Proton shows the Linux file system as a drive).
    fn pass_home(&self, s: &[u8], hits: &mut Hits) -> Option<Vec<u8>> {
        if find(s, b"home", 0).is_none() && find(s, b"media", 0).is_none() {
            return None;
        }
        let mut edits: Vec<Edit> = Vec::new();
        let mut i = 0;
        while i < s.len() {
            if !is_sep(s[i]) || (i > 0 && is_sep(s[i - 1])) || !home_may_start(s, i) {
                i += 1;
                continue;
            }
            let word = skip_seps(s, i);
            let Some(after) = home_words(s, word) else {
                i += 1;
                continue;
            };
            if after >= s.len() || !is_sep(s[after]) {
                i += 1;
                continue;
            }
            let seg = skip_seps(s, after);
            let end = seg_end(s, seg);
            if end == seg {
                i += 1;
                continue;
            }
            edits.push((seg, end, MASKED_USER.to_vec()));
            hits.paths += 1;
            i = end;
        }
        applied(s, &edits)
    }

    /// I1: a run of exactly 17 digits that is an id (and no fraction).
    fn pass_decimal(&self, s: &[u8], hits: &mut Hits) -> Option<Vec<u8>> {
        let mut edits: Vec<Edit> = Vec::new();
        let mut i = 0;
        while i < s.len() {
            if !s[i].is_ascii_digit() {
                i += 1;
                continue;
            }
            let start = i;
            while i < s.len() && s[i].is_ascii_digit() {
                i += 1;
            }
            if i - start != 17 {
                continue;
            }
            if start >= 2 && s[start - 1] == b'.' && s[start - 2].is_ascii_digit() {
                continue;
            }
            let value = s[start..i].iter().fold(0u64, |v, d| v.wrapping_mul(10).wrapping_add((d - b'0') as u64));
            if is_steam_id(value) {
                edits.push((start, i, self.tag(value)));
                hits.dec += 1;
            }
        }
        applied(s, &edits)
    }

    /// I2 and I3: a word of 15 or 16 hex digits, with or without `0x`, that is an id.
    fn pass_hex(&self, s: &[u8], hits: &mut Hits) -> Option<Vec<u8>> {
        let mut edits: Vec<Edit> = Vec::new();
        let mut i = 0;
        while i < s.len() {
            if !is_word(s[i]) {
                i += 1;
                continue;
            }
            let start = i;
            while i < s.len() && is_word(s[i]) {
                i += 1;
            }
            let word = &s[start..i];
            let digits = match word.len() {
                15 | 16 => word,
                17 | 18 if word[0] == b'0' && (word[1] == b'x' || word[1] == b'X') => &word[2..],
                _ => continue,
            };
            let Some(value) = hex_value(digits) else { continue };
            if is_steam_id(value) {
                edits.push((start, i, self.tag(value)));
                hits.hex += 1;
            }
        }
        applied(s, &edits)
    }

    /// B1 and B2: an id inside a list of two-digit hex bytes, in either byte order. Every constant is
    /// located on the list as it came in; the masks are applied afterwards.
    fn pass_byte_dumps(&self, s: &[u8], hits: &mut Hits) -> Option<Vec<u8>> {
        if !dump_hint(s) {
            return None;
        }
        // Tokens: (start, value, whether exactly one space or a comma and a space joins it to the one before).
        let mut tokens: Vec<(usize, u8, bool)> = Vec::new();
        let mut i = 0;
        while i < s.len() {
            if !is_word(s[i]) {
                i += 1;
                continue;
            }
            let start = i;
            while i < s.len() && is_word(s[i]) {
                i += 1;
            }
            if i - start != 2 {
                continue;
            }
            let (Some(high), Some(low)) = (hex_digit(s[start]), hex_digit(s[start + 1])) else { continue };
            let joined = tokens.last().is_some_and(|&(previous, _, _)| {
                let gap = &s[previous + 2..start];
                gap == b" " || gap == b", "
            });
            tokens.push((start, high << 4 | low, joined));
        }
        if tokens.len() < 5 {
            return None;
        }
        let mut masked = vec![false; tokens.len()];
        let mut inserts: Vec<(usize, Vec<u8>)> = Vec::new();
        let mut list_start = 0;
        while list_start < tokens.len() {
            let mut list_end = list_start + 1;
            while list_end < tokens.len() && tokens[list_end].2 {
                list_end += 1;
            }
            let value = |t: usize| tokens[t].1 as u64;
            let mut j = list_start;
            while j + 4 <= list_end {
                let quad = [tokens[j].1, tokens[j + 1].1, tokens[j + 2].1, tokens[j + 3].1];
                if quad == [0x01, 0x00, 0x10, 0x01] {
                    let n = (j - list_start).min(4);
                    if n > 0 {
                        masked[j - n..j].fill(true);
                        hits.bytes += 1;
                    }
                    if n == 4 && !matches!(self.tags, Tags::Mask) {
                        let id = 0x0110_0001u64 << 32
                            | value(j - 1) << 24
                            | value(j - 2) << 16
                            | value(j - 3) << 8
                            | value(j - 4);
                        inserts.push((j + 3, self.tag(id)));
                    }
                } else if quad == [0x01, 0x10, 0x00, 0x01] {
                    let n = (list_end - (j + 4)).min(4);
                    if n > 0 {
                        masked[j + 4..j + 4 + n].fill(true);
                        hits.bytes += 1;
                    }
                    if n == 4 && !matches!(self.tags, Tags::Mask) {
                        let id = 0x0110_0001u64 << 32
                            | value(j + 4) << 24
                            | value(j + 5) << 16
                            | value(j + 6) << 8
                            | value(j + 7);
                        inserts.push((j + 7, self.tag(id)));
                    }
                }
                j += 1;
            }
            list_start = list_end;
        }
        let mut edits: Vec<Edit> = Vec::new();
        for (t, &(start, _, _)) in tokens.iter().enumerate() {
            if masked[t] {
                edits.push((start, start + 2, b"..".to_vec()));
            }
            for (after, tag) in &inserts {
                if *after == t {
                    let mut text = Vec::with_capacity(tag.len() + 3);
                    text.extend_from_slice(b" <");
                    text.extend_from_slice(tag);
                    text.push(b'>');
                    edits.push((start + 2, start + 2, text));
                }
            }
        }
        applied(s, &edits)
    }

    /// T1: an old-shape tag (`peer-` and 8 lower-case hex digits) becomes the new tag of the same player.
    fn pass_old_tags(&self, s: &[u8], hits: &mut Hits) -> Option<Vec<u8>> {
        let mut edits: Vec<Edit> = Vec::new();
        let mut from = 0;
        while let Some(at) = find(s, b"peer-", from) {
            let digits = at + 5;
            from = digits;
            let Some(low) = old_tag_value(s, digits) else { continue };
            edits.push((at, digits + 8, self.tag_of_old(low)));
            hits.old_tags += 1;
            from = digits + 8;
        }
        applied(s, &edits)
    }

    /// N1: a character name this scrubber knows, as a whole word, becomes its tag.
    fn pass_names(&self, s: &[u8], hits: &mut Hits) -> Option<Vec<u8>> {
        mask_names(s, &self.names, hits)
    }

    /// A scrubber whose rules panic on every line that contains `marker` (the containment test).
    #[cfg(test)]
    fn panicking_on(marker: &'static [u8]) -> Self {
        let mut scrubber = Self::shapes(Tags::Mask);
        scrubber.panic_on = Some(marker);
        scrubber
    }
}

/// The shape-only scrubber with the process key: what core itself uses (the host's bundle, the
/// overlay's export).
pub fn global() -> &'static Scrubber {
    static GLOBAL: OnceLock<Scrubber> = OnceLock::new();
    GLOBAL.get_or_init(|| Scrubber::shapes(Tags::Global))
}

// ---- character names (N1; docs/plans/2026-12-07b/04-session-side-fixes.md item 4) ----
//
// Test 8's uploads and the host's forwarded copies held both players' character names (no id, folder or secret: the
// scrub counters were 0). The names this game knows (its own and the other players' in its world) are masked in what
// leaves the PC: the lines a guest forwards and the host's copy of them ([`mask_learned_names`]), and the launcher's
// upload ([`Scrubber::add_character_name`], learned from the mod log's own [`NAME_LINE`] lines before it stages). The
// run log on the PC keeps them for the owner's own reading.

/// What a character name is replaced by without a key.
const MASKED_NAME: &[u8] = b"<character>";

/// The mod log's line that names a character to mask (the DLL writes it once per name; the launcher reads it back).
pub const NAME_LINE: &str = "privacy: character name to mask: ";

/// The name as it is masked, if it can be: trimmed, 2 to 32 characters, no line break. A one-letter name would mask
/// that letter in every line.
pub fn usable_name(name: &str) -> Option<&str> {
    let name = name.trim();
    let chars = name.chars().count();
    ((2..=32).contains(&chars) && !name.contains(['\n', '\r'])).then_some(name)
}

/// The tag of a character name under a key: `char-` and 8 hex digits of SHA-256 over the key, a fixed domain text and
/// the name's UTF-8 bytes (the same keyed scheme as the player tags; two PCs with one password make one tag).
pub fn char_tag_with(key: &[u8; 32], name: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(key);
    hasher.update(b"unseamless character name");
    hasher.update(name.as_bytes());
    let digest = hasher.finalize();
    format!("char-{:08x}", u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]))
}

fn name_tag(tags: &Tags, name: &[u8]) -> Vec<u8> {
    let name = String::from_utf8_lossy(name);
    match tags {
        Tags::Global => char_tag_with(tag_key(), &name).into_bytes(),
        Tags::Key(key) => char_tag_with(key, &name).into_bytes(),
        Tags::Mask => MASKED_NAME.to_vec(),
    }
}

/// Whether a byte belongs to a word around a name: a letter, a digit, `_`, or any byte of a non-ASCII character.
fn name_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

/// Every whole-word copy of a name in `names` (longest first) replaced by its tag (pure); `None` when nothing changed.
/// A name inside a longer word is left.
fn mask_names(s: &[u8], names: &[(Vec<u8>, Vec<u8>)], hits: &mut Hits) -> Option<Vec<u8>> {
    let mut current: Option<Vec<u8>> = None;
    for (literal, tag) in names {
        let line = current.as_deref().unwrap_or(s);
        let mut edits: Vec<Edit> = Vec::new();
        let mut from = 0;
        while let Some(at) = find(line, literal, from) {
            let end = at + literal.len();
            let before = at > 0 && name_word_byte(line[at - 1]);
            let after = end < line.len() && name_word_byte(line[end]);
            if before || after {
                from = at + 1;
                continue;
            }
            edits.push((at, end, tag.clone()));
            hits.names += 1;
            from = end;
        }
        if let Some(next) = applied(line, &edits) {
            current = Some(next);
        }
    }
    current
}

/// The character names this process learned ([`learn_character_name`]) with their tags under the process key; longest
/// first.
static LEARNED: RwLock<Vec<(Vec<u8>, Vec<u8>)>> = RwLock::new(Vec::new());
/// The most names one process keeps (a session has four players; their new characters add a few).
const LEARNED_MAX: usize = 32;

/// Learn one character name of this game (its own, or another player's in its world): from now on
/// [`mask_learned_names`] masks it. `Some(tag)` the first time a name is learned, else `None` (known, refused by
/// [`usable_name`], or the list is full). Never logs (the caller writes the [`NAME_LINE`]).
pub fn learn_character_name(name: &str) -> Option<String> {
    let name = usable_name(name)?;
    let mut list = LEARNED.write().unwrap_or_else(|p| p.into_inner());
    if list.len() >= LEARNED_MAX || list.iter().any(|(have, _)| have == name.as_bytes()) {
        return None;
    }
    let tag = name_tag(&Tags::Global, name.as_bytes());
    list.push((name.as_bytes().to_vec(), tag.clone()));
    list.sort_by_key(|(literal, _)| std::cmp::Reverse(literal.len()));
    Some(String::from_utf8_lossy(&tag).into_owned())
}

/// How many character names this process learned.
pub fn learned_name_count() -> usize {
    LEARNED.read().map_or(0, |l| l.len())
}

/// A text on its way off the PC with every learned character name masked (the guest's forwarded lines, the host's copy
/// of them). Contained: a panic leaves the same placeholder as a scrub panic. Never logs.
pub fn mask_learned_names(text: &str, hits: &mut Hits) -> String {
    let list = LEARNED.read().unwrap_or_else(|p| p.into_inner());
    if list.is_empty() {
        return text.to_string();
    }
    match catch_unwind(AssertUnwindSafe(|| mask_names(text.as_bytes(), &list, hits))) {
        Ok(Some(changed)) => into_string(changed),
        Ok(None) => text.to_string(),
        Err(_) => {
            SCRUB_PANICS.fetch_add(1, Ordering::Relaxed);
            format!("<line dropped by the privacy scrub: {} bytes>", text.len())
        }
    }
}

/// The character names a mod log's [`NAME_LINE`] lines name (pure; the launcher reads them before it stages), in
/// order, each once.
pub fn names_in_log(log: &[u8]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in log.split(|b| *b == b'\n') {
        let Some(at) = find(line, NAME_LINE.as_bytes(), 0) else { continue };
        let (name, _) = split_terminator(&line[at + NAME_LINE.len()..]);
        let name = String::from_utf8_lossy(name);
        if let Some(name) = usable_name(&name)
            && !out.iter().any(|have| have == name)
        {
            out.push(name.to_string());
        }
    }
    out
}

const REDACTED: &[u8] = b"<redacted>";
const MASKED_ID: &[u8] = b"<steam-id>";
const MASKED_USER: &[u8] = b"<user>";

/// One replacement: the bytes `start..end` of the line become the text.
type Edit = (usize, usize, Vec<u8>);

/// One rule (or two that share a scan): the line in, the changed line out, `None` when it changed nothing.
type Pass = fn(&Scrubber, &[u8], &mut Hits) -> Option<Vec<u8>>;

/// The line with its edits (in order, not overlapping) applied; `None` when there are none.
fn applied(s: &[u8], edits: &[Edit]) -> Option<Vec<u8>> {
    if edits.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() + 32);
    let mut at = 0;
    for (start, end, with) in edits {
        if *start < at || *end < *start || *end > s.len() {
            continue; // never expected; an edit that does not fit is left out rather than trusted
        }
        out.extend_from_slice(&s[at..*start]);
        out.extend_from_slice(with);
        at = *end;
    }
    out.extend_from_slice(&s[at..]);
    Some(out)
}

fn into_string(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// A piece that ends a line: its text and its terminator (`\n`, `\r\n`, a lone `\r` at the very end, or
/// nothing).
fn split_terminator(piece: &[u8]) -> (&[u8], &[u8]) {
    let mut end = piece.len();
    if end > 0 && piece[end - 1] == b'\n' {
        end -= 1;
    }
    if end > 0 && piece[end - 1] == b'\r' {
        end -= 1;
    }
    piece.split_at(end)
}

fn is_sep(b: u8) -> bool {
    b == b'\\' || b == b'/'
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}

fn is_ident(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn skip_seps(s: &[u8], mut at: usize) -> usize {
    while at < s.len() && is_sep(s[at]) {
        at += 1;
    }
    at
}

/// What one look at a line finds: enough to say which rules cannot match it.
struct Seen {
    equals: bool,
    slash: bool,
    backslash: bool,
    dash: bool,
    /// The longest run of decimal digits.
    digits: usize,
    /// The longest run of letters and digits.
    word: usize,
    /// How many runs of letters and digits are exactly two long (a byte list needs five).
    word_of_two: usize,
}

impl Seen {
    fn of(line: &[u8]) -> Self {
        let mut seen = Seen { equals: false, slash: false, backslash: false, dash: false, digits: 0, word: 0, word_of_two: 0 };
        let (mut digits, mut word) = (0usize, 0usize);
        for &b in line {
            if b.is_ascii_digit() {
                digits += 1;
                word += 1;
                continue;
            }
            seen.digits = seen.digits.max(digits);
            digits = 0;
            if b.is_ascii_alphabetic() {
                word += 1;
                continue;
            }
            seen.word = seen.word.max(word);
            seen.word_of_two += usize::from(word == 2);
            word = 0;
            match b {
                b'=' => seen.equals = true,
                b'/' => seen.slash = true,
                b'\\' => seen.backslash = true,
                b'-' => seen.dash = true,
                _ => {}
            }
        }
        seen.digits = seen.digits.max(digits);
        seen.word = seen.word.max(word);
        seen.word_of_two += usize::from(word == 2);
        seen
    }
}

/// Where `needle` starts in `hay`, at or after `from`.
fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let (&first, rest) = needle.split_first()?;
    let mut at = from;
    while at + needle.len() <= hay.len() {
        at += hay[at..=hay.len() - needle.len()].iter().position(|b| *b == first)?;
        if hay[at + 1..].starts_with(rest) {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// Like [`find`], with ASCII letters of the text folded to lower case (`needle` is lower case).
fn find_folded(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let (&first, rest) = needle.split_first()?;
    let mut at = from;
    while at + needle.len() <= hay.len() {
        at += hay[at..=hay.len() - needle.len()].iter().position(|b| b.to_ascii_lowercase() == first)?;
        if hay[at + 1..at + needle.len()].iter().zip(rest).all(|(a, b)| a.to_ascii_lowercase() == *b) {
            return Some(at);
        }
        at += 1;
    }
    None
}

fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// The value of at most 16 hex digits; `None` when one of them is no hex digit.
fn hex_value(digits: &[u8]) -> Option<u64> {
    if digits.is_empty() || digits.len() > 16 {
        return None;
    }
    let mut value = 0u64;
    for d in digits {
        value = value << 4 | hex_digit(*d)? as u64;
    }
    Some(value)
}

const SECRET_SUFFIXES: [&[u8]; 5] = [b"password", b"passwd", b"webhook", b"token", b"secret"];

fn secret_suffix(name: &[u8]) -> bool {
    SECRET_SUFFIXES.iter().any(|suffix| {
        name.len() >= suffix.len()
            && name[name.len() - suffix.len()..].iter().zip(suffix.iter()).all(|(a, b)| a.to_ascii_lowercase() == *b)
    })
}

/// Whether a setting's name says its value is a secret (the S1 name test): it ends, in any case, in
/// `password`, `passwd`, `webhook`, `token` or `secret`.
pub fn secret_key_name(name: &str) -> bool {
    secret_suffix(name.as_bytes())
}

/// A profile folder as the P1 rule stores it, or `None` when the value is too short to be one.
fn normalised_literal(value: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(value.len());
    for &b in value.as_bytes() {
        let b = if b == b'/' { b'\\' } else { b.to_ascii_lowercase() };
        if b == b'\\' && out.last() == Some(&b'\\') {
            continue;
        }
        out.push(b);
    }
    while out.last() == Some(&b'\\') {
        out.pop();
    }
    let bare_root = out.len() == 2 && out[1] == b':';
    (out.len() >= 6 && out.contains(&b'\\') && !bare_root).then_some(out)
}

/// Where a P1 literal that starts at `at` ends, when it is there and what follows it ends a path part.
fn literal_end(s: &[u8], at: usize, literal: &[u8]) -> Option<usize> {
    let mut i = at;
    for &c in literal {
        if c == b'\\' {
            if i >= s.len() || !is_sep(s[i]) {
                return None;
            }
            i = skip_seps(s, i);
        } else {
            if i >= s.len() || s[i].to_ascii_lowercase() != c {
                return None;
            }
            i += 1;
        }
    }
    match s.get(i) {
        None => Some(i),
        Some(&b) if is_sep(b) || b.is_ascii_whitespace() || matches!(b, b'"' | b'\'' | b')' | b']' | b',' | b';') => {
            Some(i)
        }
        _ => None,
    }
}

/// `<letter>:` right before the separators at `seps`.
fn drive_before(s: &[u8], seps: usize) -> bool {
    seps >= 2 && s[seps - 1] == b':' && s[seps - 2].is_ascii_alphabetic()
}

/// A network share right before the separators at `seps`: two backslashes and a host name, or those
/// and one more folder (the share).
fn share_before(s: &[u8], seps: usize) -> bool {
    let Some(first) = part_start(s, seps) else { return false };
    if leads_share(s, first) {
        return true;
    }
    if first == 0 || !is_sep(s[first - 1]) {
        return false;
    }
    let mut between = first - 1;
    while between > 0 && is_sep(s[between - 1]) {
        between -= 1;
    }
    part_start(s, between).is_some_and(|host| leads_share(s, host))
}

/// Where the path part that ends at `end` starts (a run without separators, spaces or control bytes);
/// `None` when it is empty.
fn part_start(s: &[u8], end: usize) -> Option<usize> {
    let mut start = end;
    while start > 0 && !is_sep(s[start - 1]) && s[start - 1] > b' ' && s[start - 1] != 0x7f {
        start -= 1;
    }
    (start < end).then_some(start)
}

fn leads_share(s: &[u8], at: usize) -> bool {
    at >= 2 && s[at - 1] == b'\\' && s[at - 2] == b'\\'
}

/// Where the folder name that starts at `at` ends: at the first byte no folder name holds, or the
/// line end. A "name" of more than 64 bytes is prose: it ends at its first space (or after 64 bytes,
/// on a character boundary).
fn seg_end(s: &[u8], at: usize) -> usize {
    let mut end = at;
    while end < s.len() && !ends_seg(s[end]) {
        end += 1;
    }
    if end - at <= 64 {
        return end;
    }
    if let Some(space) = s[at..end].iter().position(|b| *b == b' ') {
        return at + space;
    }
    let mut cut = at + 64;
    while cut < end && s[cut] & 0xC0 == 0x80 {
        cut += 1;
    }
    cut
}

fn ends_seg(b: u8) -> bool {
    matches!(b, b'\\' | b'/' | b'"' | b'<' | b'>' | b'|' | b':' | b'*' | b'?') || b < 0x20 || b == 0x7f
}

const KEPT_NAMES: [&[u8]; 4] = [b"public", b"default", b"default user", b"all users"];

/// The folders under `Users` that belong to nobody.
fn kept_name(seg: &[u8]) -> bool {
    KEPT_NAMES.iter().any(|kept| seg.eq_ignore_ascii_case(kept))
}

/// Whether a Linux home path may start with the separators at `at`: at the line start, after
/// whitespace, a quote, `=`, `(`, or a drive letter and its colon.
fn home_may_start(s: &[u8], at: usize) -> bool {
    if at == 0 {
        return true;
    }
    let before = s[at - 1];
    before.is_ascii_whitespace()
        || matches!(before, b'"' | b'\'' | b'=' | b'(')
        || (before == b':' && at >= 2 && s[at - 2].is_ascii_alphabetic())
}

/// Where the folder words of a Linux home end, when they start at `at`: `home`, `var/home`,
/// `run/media` or `media` (lower case only).
fn home_words(s: &[u8], at: usize) -> Option<usize> {
    let rest = s.get(at..)?;
    if rest.starts_with(b"home") {
        return Some(at + 4);
    }
    for (first, second) in HOME_PAIRS {
        if rest.starts_with(first) && rest.get(first.len()).is_some_and(|b| is_sep(*b)) {
            let next = skip_seps(s, at + first.len());
            if s[next..].starts_with(second) {
                return Some(next + second.len());
            }
        }
    }
    if rest.starts_with(b"media") {
        return Some(at + 5);
    }
    None
}

const HOME_PAIRS: [(&[u8], &[u8]); 2] = [(b"var", b"home"), (b"run", b"media")];

/// A cheap test that a line can hold one of the two id constants as a byte list at all.
fn dump_hint(s: &[u8]) -> bool {
    DUMP_HINTS.iter().any(|needle| find(s, needle, 0).is_some())
}

/// The last three bytes of either constant, with every mix of the two list separators.
const DUMP_HINTS: [&[u8]; 8] = [
    b"00 10 01",
    b"00, 10, 01",
    b"00, 10 01",
    b"00 10, 01",
    b"10 00 01",
    b"10, 00, 01",
    b"10, 00 01",
    b"10 00, 01",
];

/// The value of the 8 lower-case hex digits at `at`, when they are there and no letter or digit follows.
fn old_tag_value(s: &[u8], at: usize) -> Option<u32> {
    let digits = s.get(at..at + 8)?;
    if !digits.iter().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b)) {
        return None;
    }
    if s.get(at + 8).is_some_and(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    hex_value(digits).map(|v| v as u32)
}

// ---- containment ----

thread_local! {
    /// Set while this thread is inside the rules. The DLL's panic hook returns at once when it is set:
    /// a hook that logged would re-enter the very sink that is scrubbing (and, in the inline writer,
    /// the logger's own lock).
    static IN_SCRUB: Cell<bool> = const { Cell::new(false) };
}

static SCRUB_PANICS: AtomicU32 = AtomicU32::new(0);

/// Whether this thread is inside the rules right now (false when its thread-local is already gone).
pub fn in_scrub() -> bool {
    IN_SCRUB.try_with(|flag| flag.get()).unwrap_or(false)
}

/// How many lines the rules panicked on in this process. Each cost exactly that line.
pub fn scrub_panics() -> u32 {
    SCRUB_PANICS.load(Ordering::Relaxed)
}

/// Scrub one line (without its terminator) into `out`, whatever the rules do. A line over
/// [`MAX_LINE`] is not looked at: a placeholder stands for it (returns true). A panic inside the
/// rules leaves a placeholder too, is counted, and returns false; nothing is logged about it.
pub fn contained_line_bytes(s: &Scrubber, line: &[u8], out: &mut Vec<u8>, hits: &mut Hits) -> bool {
    if line.len() > MAX_LINE {
        out.extend_from_slice(TOO_LONG_PLACEHOLDER.as_bytes());
        return true;
    }
    let keep = out.len();
    let was = IN_SCRUB.try_with(|flag| flag.replace(true)).unwrap_or(false);
    let done = catch_unwind(AssertUnwindSafe(|| s.line_bytes(line, out, hits)));
    let _ = IN_SCRUB.try_with(|flag| flag.set(was));
    if done.is_ok() {
        return true;
    }
    out.truncate(keep);
    out.extend_from_slice(format!("<line dropped by the privacy scrub: {} bytes>", line.len()).as_bytes());
    SCRUB_PANICS.fetch_add(1, Ordering::Relaxed);
    false
}

/// What stands for a line over [`MAX_LINE`] (also written by the DLL's file sink for a line its
/// framer gave up on).
pub const TOO_LONG_PLACEHOLDER: &str = "<line over 65536 bytes dropped by the privacy scrub>";

/// [`contained_line_bytes`] for every line of a text (at `\n`; a `\r` before it stays outside).
pub fn contained_text(s: &Scrubber, text: &str, hits: &mut Hits) -> String {
    let mut out = Vec::with_capacity(text.len() + 16);
    for piece in text.split_inclusive('\n') {
        let (body, terminator) = split_terminator(piece.as_bytes());
        contained_line_bytes(s, body, &mut out, hits);
        out.extend_from_slice(terminator);
    }
    into_string(out)
}

// ---- the independent check ----

/// Why a finished line must not leave the PC, if it must not: the first of `id-digits`, `id-hex`,
/// `id-bytes`, `old-tag`, `user-folder` that applies. Written on its own (it shares only
/// [`is_steam_id`] with the rules) and broader than they are: no drive is needed before `Users`, a
/// fraction is no excuse, a hex id may sit inside a longer word. Where the two disagree, the caller
/// withholds that one line.
pub fn objection(line: &[u8]) -> Option<&'static str> {
    if check_digits(line) {
        Some("id-digits")
    } else if check_hex(line) {
        Some("id-hex")
    } else if check_bytes(line) {
        Some("id-bytes")
    } else if check_old_tag(line) {
        Some("old-tag")
    } else if check_user_folder(line) {
        Some("user-folder")
    } else {
        None
    }
}

/// Any run of exactly 17 decimal digits that is an id.
fn check_digits(line: &[u8]) -> bool {
    let mut run = 0usize;
    let mut value = 0u64;
    for byte in line.iter().copied().map(Some).chain(std::iter::once(None)) {
        match byte {
            Some(b) if b.is_ascii_digit() => {
                run += 1;
                value = value.wrapping_mul(10).wrapping_add((b - b'0') as u64);
            }
            _ => {
                if run == 17 && is_steam_id(value) {
                    return true;
                }
                run = 0;
                value = 0;
            }
        }
    }
    false
}

/// Any run of 15 or 16 hex digits that is an id.
fn check_hex(line: &[u8]) -> bool {
    let mut run = 0usize;
    let mut value = 0u64;
    for byte in line.iter().copied().map(Some).chain(std::iter::once(None)) {
        let digit = byte.filter(u8::is_ascii).and_then(|b| (b as char).to_digit(16));
        match digit {
            Some(d) => {
                run += 1;
                value = value << 4 | d as u64;
            }
            None => {
                if (run == 15 || run == 16) && is_steam_id(value) {
                    return true;
                }
                run = 0;
                value = 0;
            }
        }
    }
    false
}

/// One of the two id constants as a byte list, with a byte beside it on the side the account number
/// is on.
fn check_bytes(line: &[u8]) -> bool {
    let two_hex = |at: usize| line.get(at..at + 2).is_some_and(|pair| pair.iter().all(|b| b.is_ascii_hexdigit()));
    for sep in CHECK_SEPARATORS {
        let little = CHECK_LITTLE.join(sep);
        let big = CHECK_BIG.join(sep);
        let mut at = 0;
        while at + little.len() <= line.len() {
            let here = &line[at..at + little.len()];
            if here == little.as_slice() {
                let before = 2 + sep.len();
                if at >= before && two_hex(at - before) && &line[at - sep.len()..at] == sep {
                    return true;
                }
            } else if here == big.as_slice() {
                let after = at + big.len();
                if line.get(after..after + sep.len()) == Some(sep) && two_hex(after + sep.len()) {
                    return true;
                }
            }
            at += 1;
        }
    }
    false
}

const CHECK_SEPARATORS: [&[u8]; 2] = [b" ", b", "];
const CHECK_LITTLE: [&[u8]; 4] = [b"01", b"00", b"10", b"01"];
const CHECK_BIG: [&[u8]; 4] = [b"01", b"10", b"00", b"01"];
const CHECK_NOBODY: [&[u8]; 4] = [b"public", b"default", b"default user", b"all users"];
const CHECK_HOME_PAIRS: [(&[u8], &[u8]); 2] = [(b"var", b"home"), (b"run", b"media")];

/// The old tag shape: `peer-`, 8 lower-case hex digits, then no letter or digit.
fn check_old_tag(line: &[u8]) -> bool {
    let mut at = 0;
    while at + 13 <= line.len() {
        if &line[at..at + 5] == b"peer-"
            && line[at + 5..at + 13].iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            && !line.get(at + 13).is_some_and(|b| b.is_ascii_alphanumeric())
        {
            return true;
        }
        at += 1;
    }
    false
}

/// A named folder under any `Users` folder, or under a Linux home.
fn check_user_folder(line: &[u8]) -> bool {
    let slash = |b: u8| b == b'/' || b == b'\\';
    let past_slashes = |mut at: usize| {
        while at < line.len() && slash(line[at]) {
            at += 1;
        }
        at
    };
    // Where a folder name ends (the same cut the rules make, written again here).
    let name_end = |at: usize| {
        let mut end = at;
        while end < line.len() && !(b"\\/\"<>|:*?".contains(&line[end]) || line[end] < 0x20 || line[end] == 0x7f) {
            end += 1;
        }
        if end - at > 64 {
            end = match line[at..end].iter().position(|b| *b == b' ') {
                Some(space) => at + space,
                None => at + 64,
            };
        }
        end
    };
    for at in 0..line.len() {
        if !slash(line[at]) {
            continue;
        }
        // `Users`, in any case, between separators.
        if line.get(at + 1..at + 6).is_some_and(|w| w.eq_ignore_ascii_case(b"users"))
            && line.get(at + 6).is_some_and(|b| slash(*b))
        {
            let name = past_slashes(at + 6);
            let end = name_end(name);
            let kept = CHECK_NOBODY.iter().any(|k| line[name..end].eq_ignore_ascii_case(k));
            if end > name && !kept {
                return true;
            }
        }
        // A Linux home: only where a path can start.
        if at > 0 && slash(line[at - 1]) {
            continue;
        }
        let starts = at == 0
            || line[at - 1].is_ascii_whitespace()
            || b"\"'=(".contains(&line[at - 1])
            || (line[at - 1] == b':' && at >= 2 && line[at - 2].is_ascii_alphabetic());
        if !starts {
            continue;
        }
        let word = past_slashes(at);
        let rest = &line[word..];
        let mut after = None;
        if rest.starts_with(b"home") {
            after = Some(word + 4);
        } else if rest.starts_with(b"media") {
            after = Some(word + 5);
        } else {
            for (first, second) in CHECK_HOME_PAIRS {
                if rest.starts_with(first) && rest.get(first.len()).is_some_and(|b| slash(*b)) {
                    let next = past_slashes(word + first.len());
                    if line[next..].starts_with(second) {
                        after = Some(next + second.len());
                    }
                }
            }
        }
        if let Some(after) = after
            && line.get(after).is_some_and(|b| slash(*b))
        {
            let name = past_slashes(after);
            if name_end(name) > name {
                return true;
            }
        }
    }
    false
}

// ---- lines and files ----

/// What a [`LineFramer`] hands on.
pub enum Framed<'a> {
    /// One line: its text and its terminator (`"\n"`, `"\r\n"`, or `""` for an unfinished last line).
    Line(&'a [u8], &'a [u8]),
    /// A line passed [`MAX_LINE`]; it is skipped up to and including its newline.
    TooLong,
}

/// Joins the fragments a log record is written in into whole lines. One record reaches a writer as
/// several `write` calls (the time, the level, every formatted piece; `{:#x}` writes `0x` and its
/// digits separately), so a scrub per call could never see a whole token.
#[derive(Default)]
pub struct LineFramer {
    pending: Vec<u8>,
    skipping: bool,
}

impl LineFramer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Take a fragment and hand on every line it completes.
    pub fn push(&mut self, fragment: &[u8], emit: &mut dyn FnMut(Framed)) {
        let mut rest = fragment;
        while !rest.is_empty() {
            let Some(newline) = rest.iter().position(|b| *b == b'\n') else {
                if !self.skipping {
                    self.pending.extend_from_slice(rest);
                    if self.pending.len() > MAX_LINE {
                        self.pending.clear();
                        self.skipping = true;
                        emit(Framed::TooLong);
                    }
                }
                return;
            };
            let (head, tail) = rest.split_at(newline + 1);
            rest = tail;
            if self.skipping {
                // The rest of a line that was already answered with `TooLong`.
                self.skipping = false;
                continue;
            }
            if self.pending.is_empty() {
                Self::emit_whole(head, emit);
            } else {
                self.pending.extend_from_slice(head);
                Self::emit_whole(&self.pending, emit);
                self.pending.clear();
            }
        }
    }

    /// Hand on an unfinished last line, if one is pending. A line that is being skipped stays skipped.
    pub fn finish(&mut self, emit: &mut dyn FnMut(Framed)) {
        if !self.pending.is_empty() {
            emit(Framed::Line(&self.pending, b""));
            self.pending.clear();
        }
    }

    /// Whether the rest of a line that was answered with [`Framed::TooLong`] is still to come: input up
    /// to and including the next newline belongs to that line and is dropped. (A writer that stops
    /// framing, because its scrub was switched off, must still let that rest go by.)
    pub fn skipping(&self) -> bool {
        self.skipping
    }

    fn emit_whole(piece: &[u8], emit: &mut dyn FnMut(Framed)) {
        let (text, terminator) = split_terminator(piece);
        if text.len() > MAX_LINE {
            emit(Framed::TooLong);
        } else {
            emit(Framed::Line(text, terminator));
        }
    }
}

/// What [`copy_scrubbed`] did to one file.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStats {
    pub lines: u64,
    /// Lines the rules changed.
    pub changed: u64,
    /// Lines the check objected to after the rules ran.
    pub withheld: u64,
    /// Lines over [`MAX_LINE`].
    pub too_long: u64,
    /// Lines the rules panicked on.
    pub panics: u64,
    pub hits: Hits,
}

/// Copy a log line by line through the rules. With `check`, a line [`objection`] still objects to is
/// replaced by `<line N withheld by the privacy check: RULE>`. Terminators are written back as read.
pub fn copy_scrubbed(
    s: &Scrubber,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    check: bool,
) -> io::Result<FileStats> {
    let mut stats = FileStats::default();
    let mut raw: Vec<u8> = Vec::new();
    let mut line: Vec<u8> = Vec::new();
    loop {
        raw.clear();
        if input.read_until(b'\n', &mut raw)? == 0 {
            break;
        }
        stats.lines += 1;
        let (text, terminator) = split_terminator(&raw);
        if text.len() > MAX_LINE {
            stats.too_long += 1;
        }
        line.clear();
        let mut hits = Hits::default();
        if !contained_line_bytes(s, text, &mut line, &mut hits) {
            stats.panics += 1;
        }
        if line != text {
            stats.changed += 1;
        }
        stats.hits.add(&hits);
        if check && let Some(rule) = objection(&line) {
            line.clear();
            line.extend_from_slice(
                format!("<line {} withheld by the privacy check: {rule}>", stats.lines).as_bytes(),
            );
            stats.withheld += 1;
        }
        out.write_all(&line)?;
        out.write_all(terminator)?;
    }
    Ok(stats)
}

// ---- the dump helper ----

/// The first `show` bytes of `read` as two-digit hex bytes joined by spaces, with every Steam ID in
/// them masked. `read` is what the caller actually read (at most `show + 7` bytes, so an id that
/// starts inside the shown window is seen whole); nothing but the slice is looked at.
///
/// For a little-endian id (its constant half at `o+4..o+8`, `o` down to -3) the account bytes inside
/// the window print as `..`; for the big-endian constant the up to four bytes after it likewise.
/// After the last shown byte of an id that lies in `read` whole and lost at least one byte, the id's
/// tag follows in angle brackets.
pub fn hex_head(read: &[u8], show: usize) -> String {
    let shown = show.min(read.len());
    let mut masked = vec![false; shown];
    let mut tags: Vec<(usize, String)> = Vec::new(); // (index of the shown byte the tag follows, tag)
    for quad in 0..read.len().saturating_sub(3) {
        let constant = &read[quad..quad + 4];
        // (first account byte, the eight bytes' start, byte order) of the id this constant belongs to.
        let (account, whole, little) = if constant == [0x01, 0x00, 0x10, 0x01] {
            (quad as isize - 4, quad as isize - 4, true)
        } else if constant == [0x01, 0x10, 0x00, 0x01] {
            (quad as isize + 4, quad as isize, false)
        } else {
            continue;
        };
        let mut any = false;
        for i in account.max(0)..(account + 4).min(shown as isize) {
            masked[i as usize] = true;
            any = true;
        }
        if !any || whole < 0 || whole as usize + 8 > read.len() {
            continue;
        }
        let whole = whole as usize;
        let mut eight = [0u8; 8];
        eight.copy_from_slice(&read[whole..whole + 8]);
        let id = if little { u64::from_le_bytes(eight) } else { u64::from_be_bytes(eight) };
        let last_shown = (whole + 7).min(shown - 1);
        tags.push((last_shown, peer_tag(id)));
    }
    let mut out = String::with_capacity(shown * 3 + 24);
    for (i, byte) in read[..shown].iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        if masked[i] {
            out.push_str("..");
        } else {
            out.push_str(&format!("{byte:02x}"));
        }
        for (after, tag) in &tags {
            if *after == i {
                out.push_str(&format!(" <{tag}>"));
            }
        }
    }
    out
}

// ---- small helpers ----

/// A TOML error without any of the file's text: `line L column C: KIND`. `Display` of the error
/// prints the offending source line, and the message alone is not safe either (a wrong-type message
/// quotes the value, which for an unquoted all-digit password is the password). KIND is the first
/// line of the message with everything from its first to its last quote or backtick removed
/// (first-to-last, not pair by pair: a quoted value can hold an escaped quote), cut to 120 characters.
/// Without a position (or with one beyond `source`) the result is KIND alone.
pub fn toml_error(e: &toml::de::Error, source: &str) -> String {
    let first = e.message().lines().next().unwrap_or("");
    let quote = |c: char| c == '`' || c == '"';
    let kind = match (first.find(quote), first.rfind(quote)) {
        (Some(from), Some(to)) => format!("{}...{}", &first[..from], &first[to + 1..]),
        _ => first.to_string(),
    };
    let kind: String = kind.chars().take(120).collect();
    let Some(before) = e.span().and_then(|span| source.get(..span.start)) else {
        return kind;
    };
    let line = 1 + before.matches('\n').count();
    let column = 1 + before.rsplit('\n').next().unwrap_or("").chars().count();
    format!("line {line} column {column}: {kind}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up id: the constant upper half and an account number. No real id is written anywhere.
    fn id(account: u32) -> u64 {
        (0x0110_0001u64 << 32) | account as u64
    }

    const KEY_A: [u8; 32] = [7u8; 32];
    const KEY_B: [u8; 32] = [9u8; 32];

    fn keyed() -> Scrubber {
        Scrubber::shapes(Tags::Key(KEY_A))
    }

    fn scrub(s: &Scrubber, line: &str) -> String {
        s.line(line, &mut Hits::default()).into_owned()
    }

    /// The profile folder shape, put together from pieces (see the module doc).
    fn users(drive: &str, name: &str, rest: &str) -> String {
        format!("{drive}:{sep}Users{sep}{name}{rest}", sep = '\\')
    }

    fn le_dump(id: u64, sep: &str) -> String {
        id.to_le_bytes().iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(sep)
    }

    fn be_dump(id: u64, sep: &str) -> String {
        id.to_be_bytes().iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(sep)
    }

    /// Lines with every raw form the rules know, for the idempotence and check tests.
    fn corpus() -> Vec<String> {
        let a = id(0x1234_5678);
        let b = id(0x0BAD_CAFE);
        vec![
            format!("steam: own SteamID {a} (via SteamAPI_SteamUser_v023)"),
            format!("rdx={a:#018x} r8=0x00007ff6abcd1234"),
            format!("key={a:#x} other={b:x} upper={b:016X}"),
            format!("net: read 0x36 from x 12 B [{}] (head)", le_dump(a, " ")),
            format!("first=[{}]", le_dump(b, ", ")),
            format!("side head {} aa bb", be_dump(a, " ")),
            format!("old tag peer-{:08x} joined", crate::diagnostics::fnv_low32(a)),
            format!("logging at DEBUG -> {}", users("C", "Some Body", "\\Games\\x.log")),
            format!("redirecting {} -> y", users("c", "somebody", "\\AppData\\Roaming\\EldenRing\\ER0000.sl2")),
            "saves under Z:\\home\\deck\\x and /var/home/deck/x and Z:\\run\\media\\deck\\disk".to_string(),
            "config: password = hunter2-very-secret".to_string(),
            "post https://discord.com/api/webhooks/123456789012345678/AbC-dEf_123 failed".to_string(),
            "an ordinary line: flag 71190 set, entity 0x1423FF8B0, m60_42_36_00".to_string(),
            "naïve café ユーザー straße İstanbul".to_string(),
            String::new(),
        ]
    }

    #[test]
    fn an_id_in_every_printed_form_becomes_the_same_tag() {
        let s = keyed();
        let a = id(0x1234_5678);
        let tag = peer_tag_with(&KEY_A, a);
        let forms = [
            format!("{a}"),
            format!("{a:#x}"),
            format!("{a:#018x}"),
            format!("{a:x}"),
            format!("{a:X}"),
            format!("{a:016x}"),
            format!("{a:016X}"),
            format!("{a:#X}"),
        ];
        for form in forms {
            assert_eq!(scrub(&s, &format!("id {form} seen")), format!("id {tag} seen"), "{form}");
            assert_eq!(scrub(&s, &form), tag, "alone: {form}");
        }
        // Letters and `_` may touch a decimal id.
        assert_eq!(scrub(&s, &format!("steam_{a}_x")), format!("steam_{tag}_x"));
        // Byte dumps: the account bytes go, the constant half stays, the tag follows.
        let masked_le = format!(".. .. .. .. 01 00 10 01 <{tag}>");
        assert_eq!(scrub(&s, &format!("[{}]", le_dump(a, " "))), format!("[{masked_le}]"));
        assert_eq!(
            scrub(&s, &format!("first=[{}]", le_dump(a, ", "))),
            format!("first=[.., .., .., .., 01, 00, 10, 01 <{tag}>]")
        );
        assert_eq!(scrub(&s, &be_dump(a, " ")), format!("01 10 00 01 .. .. .. .. <{tag}>"));
    }

    #[test]
    fn two_ids_get_two_tags_and_another_key_gives_other_tags() {
        let (a, b) = (id(1), id(2));
        let s = keyed();
        let line = format!("{a} and {b}");
        let out = scrub(&s, &line);
        assert_eq!(out, format!("{} and {}", peer_tag_with(&KEY_A, a), peer_tag_with(&KEY_A, b)));
        assert_ne!(peer_tag_with(&KEY_A, a), peer_tag_with(&KEY_A, b));
        let other = scrub(&Scrubber::shapes(Tags::Key(KEY_B)), &line);
        assert_ne!(out, other, "another key gives other tags");
        assert!(!other.contains(&peer_tag_with(&KEY_A, a)));
    }

    #[test]
    fn numbers_that_are_not_ids_are_left_alone() {
        let s = keyed();
        for line in [
            "flag 71190 set, flag 1042369000 cleared, entity 1042360100",
            "call 0x1423FF8B0 from 0x00007ff6abcd1234",
            "map m60_42_36_00 block 0x3c2a2400",
            "run 1764849000-12345 started",
            "2026-12-04T10:00:00.1234567+01:00 [INFO] tick",
            "a 19-digit number 1234567890123456789",
            "12345678901234567",
            "sha 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            "proof 0123456789abcdef0123456789abcdef",
            "[48, 8b, c4, 57, 41, 54, 41, 55]",
            "00 01 02 03 04 05 06 07",
            "peer-k1a2b3c4d and peer-other and peer-0001",
        ] {
            let mut hits = Hits::default();
            assert_eq!(s.line(line, &mut hits), line);
            assert_eq!(hits, Hits::default(), "{line}");
        }
        // An 18-digit number that starts like an id (an id and one more digit) is no id; neither is an
        // id's hex with one more digit.
        let a = id(0x0042_4242);
        for line in [format!("{a}7"), format!("7{a}"), format!("{a:#x}f"), format!("{a:x}0")] {
            assert_eq!(scrub(&s, &line), line);
        }
    }

    #[test]
    fn the_id_range_ends_are_exact() {
        let s = keyed();
        let (low, high) = (id(0), id(u32::MAX));
        for inside in [low, high] {
            assert!(is_steam_id(inside));
            assert_eq!(scrub(&s, &format!("{inside}")), peer_tag_with(&KEY_A, inside));
            assert_eq!(scrub(&s, &format!("{inside:#x}")), peer_tag_with(&KEY_A, inside));
        }
        for outside in [low - 1, high + 1] {
            assert!(!is_steam_id(outside));
            assert_eq!(format!("{outside}").len(), 17, "still 17 digits, and still no id");
            assert_eq!(scrub(&s, &format!("{outside}")), format!("{outside}"));
            assert_eq!(scrub(&s, &format!("{outside:#x}")), format!("{outside:#x}"));
        }
    }

    #[test]
    fn a_fraction_is_not_an_id() {
        let s = keyed();
        let a = id(42);
        let line = format!("ratio 0.{a} measured");
        assert_eq!(scrub(&s, &line), line);
        // A full stop that ends a sentence is no fraction.
        assert_eq!(scrub(&s, &format!("done.{a}")), format!("done.{}", peer_tag_with(&KEY_A, a)));
        // The check has no such excuse (it is broader on purpose).
        assert_eq!(objection(line.as_bytes()), Some("id-digits"));
    }

    #[test]
    fn byte_dump_edges() {
        let s = keyed();
        let mut hits = Hits::default();
        // Fewer than four bytes before the little-endian constant: masked, no tag.
        assert_eq!(s.line("aa bb 01 00 10 01 cc", &mut hits), ".. .. 01 00 10 01 cc");
        assert_eq!(hits.bytes, 1);
        // The big-endian constant with 0, 2 and 4 bytes after it.
        let mut hits = Hits::default();
        assert_eq!(s.line("aa 01 10 00 01", &mut hits), "aa 01 10 00 01");
        assert_eq!(hits, Hits::default());
        assert_eq!(scrub(&s, "01 10 00 01 aa bb"), "01 10 00 01 .. ..");
        let a = id(0xAABB_CCDD);
        assert_eq!(
            scrub(&s, "01 10 00 01 aa bb cc dd ee"),
            format!("01 10 00 01 .. .. .. .. <{}> ee", peer_tag_with(&KEY_A, a))
        );
        // The constant alone changes nothing and counts nothing.
        let mut hits = Hits::default();
        assert_eq!(s.line("01 00 10 01", &mut hits), "01 00 10 01");
        assert_eq!(s.line("x 01 00 10 01 y", &mut hits), "x 01 00 10 01 y");
        assert_eq!(hits, Hits::default());
        // Two spaces are no list: nothing is joined to the constant.
        assert_eq!(scrub(&s, "aa bb cc dd  01 00 10 01"), "aa bb cc dd  01 00 10 01");
        // A three-character word is no byte.
        assert_eq!(scrub(&s, "abc 01 00 10 01"), "abc 01 00 10 01");
    }

    #[test]
    fn an_old_tag_and_its_raw_id_become_the_same_new_tag() {
        let s = keyed();
        let a = id(0x0102_0304);
        let old = format!("peer-{:08x}", crate::diagnostics::fnv_low32(a));
        let new = peer_tag_with(&KEY_A, a);
        let mut hits = Hits::default();
        assert_eq!(s.line(&format!("{old} said hello to {a}"), &mut hits), format!("{new} said hello to {new}"));
        assert_eq!((hits.old_tags, hits.dec), (1, 1));
        // In a file name too.
        assert_eq!(scrub(&s, &format!("unseamless_coop-forwarded-1-2-{old}.log")), format!("unseamless_coop-forwarded-1-2-{new}.log"));
        // Nine hex digits are no old tag.
        assert_eq!(scrub(&s, "peer-0123456789"), "peer-0123456789");
    }

    #[test]
    fn scrubbing_twice_changes_nothing() {
        let profile = users("C", "Some Body", "");
        let roaming = format!("{profile}\\AppData\\Roaming");
        let mut with_env = Scrubber::with_env_values(Tags::Key(KEY_A), &[("%APPDATA%", &roaming), ("%USERPROFILE%", &profile)]);
        with_env.add_secret_literal("0123456789abcdef0123456789abcdef", "<lobby-token>");
        for s in [keyed(), Scrubber::shapes(Tags::Mask), with_env] {
            for line in corpus() {
                let once = scrub(&s, &line);
                let mut hits = Hits::default();
                let twice = s.line(&once, &mut hits).into_owned();
                assert_eq!(twice, once, "from: {line}");
                assert_eq!(hits, Hits::default(), "a second pass counted something: {once}");
            }
        }
    }

    #[test]
    fn mask_mode_never_prints_a_tag() {
        let s = Scrubber::shapes(Tags::Mask);
        let a = id(77);
        let old = format!("peer-{:08x}", crate::diagnostics::fnv_low32(a));
        let line = format!("{a} {a:#x} {old} [{}] {}", le_dump(a, " "), be_dump(a, ", "));
        let out = scrub(&s, &line);
        assert_eq!(
            out,
            "<steam-id> <steam-id> <steam-id> [.. .. .. .. 01 00 10 01] 01, 10, 00, 01, .., .., .., .."
        );
        assert!(!out.contains("peer-"));
    }

    #[test]
    fn profile_paths_are_masked() {
        let profile = users("C", "Some Body", "");
        let roaming = format!("{profile}\\AppData\\Roaming");
        let s = Scrubber::with_env_values(
            Tags::Key(KEY_A),
            &[("%APPDATA%", &roaming), ("%USERPROFILE%", &profile), ("%USERPROFILE%", &profile), ("%LOCALAPPDATA%", "D:\\Redirected\\Local")],
        );
        assert_eq!(s.literal_count(), 3, "a value given twice is one literal");
        // The env literal: mixed case, forward slashes, doubled backslashes, after the long-path prefix.
        assert_eq!(scrub(&s, "at c:\\USERS\\some body\\APPDATA\\roaming\\EldenRing\\x"), "at %APPDATA%\\EldenRing\\x");
        assert_eq!(scrub(&s, "at C:/Users/Some Body/AppData/Roaming/EldenRing"), "at %APPDATA%/EldenRing");
        assert_eq!(scrub(&s, "at C:\\\\Users\\\\Some Body\\\\Documents"), "at %USERPROFILE%\\\\Documents");
        assert_eq!(scrub(&s, "at \\\\?\\C:\\Users\\Some Body\\x"), "at \\\\?\\%USERPROFILE%\\x");
        // A name with spaces followed by a separator, and a name at the line end.
        assert_eq!(scrub(&s, &users("D", "Other Person", "\\x")), users("D", "<user>", "\\x"));
        assert_eq!(scrub(&s, &users("D", "other", "")), users("D", "<user>", ""));
        // A redirected folder that is not under Users.
        assert_eq!(scrub(&s, "cache d:\\redirected\\local\\Temp"), "cache %LOCALAPPDATA%\\Temp");
        assert_eq!(scrub(&s, "cache D:\\Redirected\\Localx\\Temp"), "cache D:\\Redirected\\Localx\\Temp");
        // No env values at all: another user's cargo registry path.
        let bare = Scrubber::shapes(Tags::Mask);
        assert_eq!(
            scrub(&bare, &users("C", "builder", "\\.cargo\\registry\\src\\index\\x.rs")),
            users("C", "<user>", "\\.cargo\\registry\\src\\index\\x.rs")
        );
        // Shares.
        assert_eq!(scrub(&bare, "\\\\server\\C$\\Users\\someone\\x"), "\\\\server\\C$\\Users\\<user>\\x");
        assert_eq!(scrub(&bare, "\\\\pc\\Users\\someone\\x"), "\\\\pc\\Users\\<user>\\x");
        // Linux homes, also behind Proton's drive letter.
        assert_eq!(scrub(&bare, "Z:\\home\\deck\\x"), "Z:\\home\\<user>\\x");
        assert_eq!(scrub(&bare, "/var/home/deck/x"), "/var/home/<user>/x");
        assert_eq!(scrub(&bare, "Z:\\run\\media\\deck\\disk"), "Z:\\run\\media\\<user>\\disk");
        assert_eq!(scrub(&bare, "path=/home/deck/.steam (ok)"), "path=/home/<user>/.steam (ok)");
        assert_eq!(scrub(&bare, "see http://site/home/index.html"), "see http://site/home/index.html");
        // Nobody's folders stay.
        for kept in ["Public", "Default", "default user", "All Users"] {
            let line = users("C", kept, "\\x");
            assert_eq!(scrub(&bare, &line), line);
        }
        // A 200-byte prose tail after a bare folder is not swallowed.
        let prose = "and then a long sentence without any of the stop characters ".repeat(4);
        assert!(prose.len() >= 200);
        assert_eq!(scrub(&bare, &users("C", "someone", &format!(" {prose}"))), users("C", "<user>", &format!(" {prose}")));
        // A folder that is not under a drive or a share is not touched (the check is broader, see there).
        assert_eq!(scrub(&bare, "D:\\Games\\Users\\thing"), "D:\\Games\\Users\\thing");
        let mut hits = Hits::default();
        let _ = s.line(&users("D", "other", "\\x"), &mut hits);
        assert_eq!(hits.paths, 1);
    }

    #[test]
    fn non_ascii_names_never_panic() {
        let s = keyed();
        for name in ["İsmail", "Straße", "ユーザー名", "Zoë Ünal"] {
            assert_eq!(scrub(&s, &users("C", name, "\\Saved Games")), users("C", "<user>", "\\Saved Games"));
            assert_eq!(scrub(&s, &format!("/home/{name}/x")), "/home/<user>/x");
        }
        // More than 64 bytes of a name without a space: the cut falls on a character boundary.
        let long = "ユ".repeat(40);
        let out = scrub(&s, &users("C", &long, ""));
        assert!(out.starts_with(&users("C", "<user>", "")), "{out}");
        // Bytes that end in the middle of a character.
        let mut bytes = users("C", "Zoë", "").into_bytes();
        bytes.pop();
        let mut out = Vec::new();
        s.line_bytes(&bytes, &mut out, &mut Hits::default());
        assert_eq!(out, users("C", "<user>", "").into_bytes());
        let mut out = Vec::new();
        s.line_bytes(&[0xff, 0xfe, b'=', 0xc3], &mut out, &mut Hits::default());
        assert_eq!(out, [0xff, 0xfe, b'=', 0xc3]);
    }

    /// A small fixed-seed generator (xorshift), so the test is the same on every run.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    #[test]
    fn random_input_never_panics_and_valid_text_stays_valid() {
        let a = id(0x00C0_FFEE);
        let fragments: Vec<String> = vec![
            " password = ".into(),
            "token=".into(),
            "secret == ".into(),
            "/api/webhooks/".into(),
            "12345/abc-DEF_".into(),
            "0123456789abcdef0123456789abcdef".into(),
            users("C", "", ""),
            "\\\\host\\share\\users\\".into(),
            "c:\\users\\some body\\appdata\\roaming".into(),
            "/home/".into(),
            " /var/home/".into(),
            "Z:\\run\\media\\".into(),
            format!("{a}"),
            format!("{a:#018x}"),
            format!("{a:x}"),
            "0.".into(),
            le_dump(a, " "),
            le_dump(a, ", "),
            be_dump(a, " "),
            "01 00 10 01".into(),
            "01 10 00 01".into(),
            " aa".into(),
            ", bb".into(),
            "peer-".into(),
            "deadbeef".into(),
            "peer-k1a2b3c4d".into(),
            "<user>".into(),
            "<redacted>".into(),
            "..".into(),
            "é".into(),
            "ユーザー".into(),
            "İ".into(),
            " ".into(),
            "\\".into(),
            "/".into(),
            "\"".into(),
            "=".into(),
            ":".into(),
            "x".repeat(70),
        ];
        let profile = users("C", "Some Body", "");
        let roaming = format!("{profile}\\AppData\\Roaming");
        let mut s = Scrubber::with_env_values(Tags::Key(KEY_A), &[("%APPDATA%", &roaming), ("%USERPROFILE%", &profile)]);
        s.add_secret_literal("0123456789abcdef0123456789abcdef", "<lobby-token>");
        let mask = Scrubber::shapes(Tags::Mask);
        let mut rng = Rng(0x2026_1204_0003);
        for n in 0..20_000 {
            // A line of text: fragments of every rule's trigger, mixed.
            let mut text = String::new();
            for _ in 0..1 + rng.below(8) {
                text.push_str(&fragments[rng.below(fragments.len())]);
            }
            let out = scrub(&s, &text);
            assert!(std::str::from_utf8(out.as_bytes()).is_ok());
            let mut bytes = Vec::new();
            s.line_bytes(text.as_bytes(), &mut bytes, &mut Hits::default());
            assert!(String::from_utf8(bytes).is_ok(), "valid text stays valid: {text}");
            let _ = scrub(&mask, &text);
            let _ = objection(text.as_bytes());
            // The same line with random bytes mixed in (any bytes at all).
            let mut raw = text.into_bytes();
            for _ in 0..rng.below(6) {
                let at = rng.below(raw.len() + 1);
                raw.insert(at, rng.next() as u8);
            }
            if n % 7 == 0 {
                raw.truncate(rng.below(raw.len() + 1));
            }
            let mut out = Vec::new();
            s.line_bytes(&raw, &mut out, &mut Hits::default());
            mask.line_bytes(&raw, &mut out, &mut Hits::default());
            let _ = objection(&raw);
            let _ = hex_head(&raw, rng.below(40));
        }
    }

    #[test]
    fn secrets_are_redacted() {
        let mut s = keyed();
        // What a TOML error used to echo: the password line of the config.
        assert_eq!(scrub(&s, "  |  password = \"hunter2-very-secret\""), "  |  password = <redacted>");
        assert_eq!(scrub(&s, "co_op_PASSWORD=abc def"), "co_op_PASSWORD= <redacted>");
        assert_eq!(scrub(&s, "log_webhook\t= \"https://x\""), "log_webhook\t= <redacted>");
        assert_eq!(scrub(&s, "set session.lobby_token = 1234"), "set session.lobby_token = <redacted>");
        // What is no secret stays.
        for line in [
            "password = \"<redacted>\"",
            "password = <redacted>",
            "password = \"\"",
            "password = ''",
            "password =",
            "joining failed (wrong co-op password)",
            "token == 0",
            "the token is 5",
            "passwords = 3",
        ] {
            assert_eq!(scrub(&s, line), line);
        }
        // Only the first key of a line is looked at: everything after its `=` goes.
        assert_eq!(scrub(&s, "password = \"\" token = abc"), "password = <redacted>");
        assert_eq!(scrub(&s, "wait=1 token = abc"), "wait=1 token = <redacted>");
        // A webhook link.
        let mut hits = Hits::default();
        assert_eq!(
            s.line("POST https://discord.com/API/Webhooks/123456789012345678/AbC-dEf_123?wait=true failed", &mut hits),
            "POST https://discord.com/API/Webhooks/<redacted>?wait=true failed"
        );
        assert_eq!(hits.secrets, 1);
        assert_eq!(scrub(&s, "see /api/webhooks/ in the docs"), "see /api/webhooks/ in the docs");
        // The lobby token literal, not inside a longer hex run.
        let token = crate::crypto::lobby_discovery_token("a made-up password");
        s.add_secret_literal(&token, "<lobby-token>");
        assert_eq!(scrub(&s, &format!("usc_pw {token} published")), "usc_pw <lobby-token> published");
        assert_eq!(scrub(&s, &format!("sha {token}00")), format!("sha {token}00"));
        assert_eq!(scrub(&s, &format!("sha ab{token}")), format!("sha ab{token}"));
        assert!(secret_key_name("password") && secret_key_name("log_Webhook") && secret_key_name("api_token"));
        assert!(!secret_key_name("forward_to_host") && !secret_key_name("tokens") && !secret_key_name(""));
    }

    #[test]
    fn text_keeps_its_line_endings() {
        let s = keyed();
        let a = id(5);
        let tag = peer_tag_with(&KEY_A, a);
        let text = format!("one {a}\r\ntwo\n\nthree {a}\r\nlast {a}");
        let expected = format!("one {tag}\r\ntwo\n\nthree {tag}\r\nlast {tag}");
        assert_eq!(s.text(&text, &mut Hits::default()), expected);
        assert_eq!(contained_text(&s, &text, &mut Hits::default()), expected);
        assert_eq!(s.text("", &mut Hits::default()), "");
        assert_eq!(s.text("\n", &mut Hits::default()), "\n");
        // A `\r` before the newline is outside the scrub: the secret rule does not swallow it.
        assert_eq!(s.text("password = abc\r\nnext", &mut Hits::default()), "password = <redacted>\r\nnext");
    }

    #[test]
    fn the_check_accepts_everything_the_scrubber_wrote() {
        let profile = users("C", "Some Body", "");
        let with_env = Scrubber::with_env_values(Tags::Key(KEY_A), &[("%USERPROFILE%", &profile)]);
        for s in [keyed(), Scrubber::shapes(Tags::Mask), with_env] {
            for line in corpus() {
                let out = scrub(&s, &line);
                assert_eq!(objection(out.as_bytes()), None, "from: {line}\n  to: {out}");
            }
        }
    }

    #[test]
    fn the_check_objects_to_each_raw_form() {
        let a = id(0x1234_5678);
        let cases = [
            (format!("id {a}"), "id-digits"),
            (format!("id {a:#x}"), "id-hex"),
            (format!("id {a:016X}"), "id-hex"),
            (format!("z{a:x}z"), "id-hex"),
            (format!("[{}]", le_dump(a, " ")), "id-bytes"),
            (format!("[{}]", le_dump(a, ", ")), "id-bytes"),
            (format!("{} ff", be_dump(a, " ")), "id-bytes"),
            ("ff 01 00 10 01".to_string(), "id-bytes"),
            ("01, 10, 00, 01, ff".to_string(), "id-bytes"),
            ("peer-0123abcd joined".to_string(), "old-tag"),
            (users("C", "someone", "\\x"), "user-folder"),
            ("D:\\Games\\Users\\thing".to_string(), "user-folder"),
            ("/home/deck/x".to_string(), "user-folder"),
            ("Z:\\run\\media\\deck".to_string(), "user-folder"),
        ];
        for (line, rule) in cases {
            assert_eq!(objection(line.as_bytes()), Some(rule), "{line}");
        }
        for clean in [
            "an ordinary line",
            "01 00 10 01",
            "01 10 00 01",
            ".. .. .. .. 01 00 10 01 <peer-k1a2b3c4d>",
            "peer-k1a2b3c4d",
            "peer-0123abcde",
            "%USERPROFILE%\\x",
        ] {
            assert_eq!(objection(clean.as_bytes()), None, "{clean}");
        }
        assert_eq!(objection(users("C", "<user>", "\\x").as_bytes()), None);
        assert_eq!(objection(users("C", "Public", "\\x").as_bytes()), None);
    }

    #[test]
    fn a_panicking_line_is_dropped_and_counted() {
        let s = Scrubber::panicking_on(b"BOOM");
        let before = scrub_panics();
        let mut out = b"kept ".to_vec();
        let mut hits = Hits::default();
        assert!(!contained_line_bytes(&s, b"a BOOM line", &mut out, &mut hits));
        assert_eq!(out, b"kept <line dropped by the privacy scrub: 11 bytes>");
        assert!(!in_scrub(), "the flag is put back");
        assert!(scrub_panics() > before);
        // The next line is scrubbed as usual.
        let a = id(3);
        let mut out = Vec::new();
        assert!(contained_line_bytes(&s, format!("id {a}").as_bytes(), &mut out, &mut hits));
        assert_eq!(out, b"id <steam-id>");
        assert_eq!(hits.dec, 1);
        // A text: only the bad line is lost.
        let text = contained_text(&s, "first\nBOOM\r\nlast", &mut Hits::default());
        assert_eq!(text, "first\n<line dropped by the privacy scrub: 4 bytes>\r\nlast");
        // An over-long line is not looked at.
        let long = vec![b'x'; MAX_LINE + 1];
        let mut out = Vec::new();
        assert!(contained_line_bytes(&s, &long, &mut out, &mut Hits::default()));
        assert_eq!(out, TOO_LONG_PLACEHOLDER.as_bytes());
    }

    fn framed(framer: &mut LineFramer, fragments: &[&[u8]], finish: bool) -> Vec<String> {
        let mut got = Vec::new();
        let mut emit = |f: Framed| match f {
            Framed::Line(text, terminator) => {
                got.push(format!("{}|{}", String::from_utf8_lossy(text), terminator.len()));
            }
            Framed::TooLong => got.push("TOO-LONG".to_string()),
        };
        for fragment in fragments {
            framer.push(fragment, &mut emit);
        }
        if finish {
            framer.finish(&mut emit);
        }
        got
    }

    #[test]
    fn the_framer_joins_fragments_into_lines() {
        let s = keyed();
        let a = id(9);
        // `{:#x}` reaches a writer as "0x" and the digits: only the joined line can be scrubbed.
        let digits = format!("{a:x}");
        let mut framer = LineFramer::new();
        let got = framed(&mut framer, &[b"10:00 key=0x", digits.as_bytes(), b" done\n"], false);
        assert_eq!(got, [format!("10:00 key=0x{digits} done|1")]);
        let line = got[0].trim_end_matches("|1");
        assert_eq!(scrub(&s, line), format!("10:00 key={} done", peer_tag_with(&KEY_A, a)));
        // Several lines in one push, with both terminators; the unfinished rest waits.
        let got = framed(&mut framer, &[b"one\r\ntwo\n\nthr", b"ee"], false);
        assert_eq!(got, ["one|2", "two|1", "|1"]);
        let got = framed(&mut framer, &[], true);
        assert_eq!(got, ["three|0"]);
        assert_eq!(framed(&mut framer, &[], true), Vec::<String>::new(), "nothing is pending twice");
        // A line over the limit: one `TooLong`, its rest is skipped across pushes, the next line is whole.
        let big = vec![b'x'; MAX_LINE];
        assert!(!framer.skipping());
        let got = framed(&mut framer, &[&big, b"y", b"more of it", b" its end\nnext line\n"], false);
        assert_eq!(got, ["TOO-LONG", "next line|1"]);
        assert!(!framer.skipping(), "the skip ended with that line's newline");
        // The same when it arrives in one piece; `finish` does not end a skip.
        let mut whole = vec![b'x'; MAX_LINE + 1];
        let got = framed(&mut framer, &[&whole], true);
        assert_eq!(got, ["TOO-LONG"]);
        assert!(framer.skipping(), "the rest of that line is still to come");
        let got = framed(&mut framer, &[b"still that line\nafter\n"], false);
        assert_eq!(got, ["after|1"]);
        assert!(!framer.skipping());
        whole.push(b'\n');
        let got = framed(&mut framer, &[&whole, b"ok\n"], false);
        assert_eq!(got, ["TOO-LONG", "ok|1"]);
    }

    #[test]
    fn hex_head_masks_ids_at_the_window_edge() {
        let a = id(0xA1B2_C3D4);
        let tag = peer_tag(a);
        // The id at offset 0 of 8 shown.
        assert_eq!(hex_head(&a.to_le_bytes(), 8), format!(".. .. .. .. 01 00 10 01 <{tag}>"));
        // The id at offset 6, its end in the look-ahead bytes: two masked bytes and the tag.
        let mut read = vec![0x10, 0x11, 0x12, 0x13, 0x14, 0x15];
        read.extend_from_slice(&a.to_le_bytes());
        read.push(0x99);
        assert_eq!(hex_head(&read, 8), format!("10 11 12 13 14 15 .. .. <{tag}>"));
        // The same without the look-ahead bytes: nothing can be known, nothing changes.
        assert_eq!(hex_head(&read[..8], 8), "10 11 12 13 14 15 d4 c3");
        // The constant right at the start: the account bytes before it were never read.
        assert_eq!(hex_head(&[0x01, 0x00, 0x10, 0x01, 0x55], 8), "01 00 10 01 55");
        // An id cut off at the front: what is left of the account number goes, no tag.
        assert_eq!(hex_head(&a.to_le_bytes()[2..], 8), ".. .. 01 00 10 01");
        // Big-endian.
        assert_eq!(hex_head(&a.to_be_bytes(), 8), format!("01 10 00 01 .. .. .. .. <{tag}>"));
        let mut read = vec![0x20, 0x21];
        read.extend_from_slice(&a.to_be_bytes());
        assert_eq!(hex_head(&read, 8), format!("20 21 01 10 00 01 .. .. <{tag}>"));
        // Input shorter than the window, and none at all.
        assert_eq!(hex_head(&[0xab, 0xcd], 8), "ab cd");
        assert_eq!(hex_head(&[], 8), "");
        assert_eq!(hex_head(&a.to_le_bytes(), 0), "");
        // What it prints passes the rules and the check unchanged.
        let shown = hex_head(&a.to_le_bytes(), 8);
        assert_eq!(scrub(global(), &shown), shown);
        assert_eq!(objection(shown.as_bytes()), None);
    }

    #[test]
    fn copy_scrubbed_withholds_only_the_objected_line() {
        let s = keyed();
        let a = id(11);
        let tag = peer_tag_with(&KEY_A, a);
        // Line 2 holds a form the rules leave and the check objects to (a hex id inside a longer word).
        let input = format!("first {a}\r\nz{a:x}z\nlast D:\\Games\\x");
        let mut out = Vec::new();
        let stats = copy_scrubbed(&s, &mut input.as_bytes(), &mut out, true).unwrap();
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!("first {tag}\r\n<line 2 withheld by the privacy check: id-hex>\nlast D:\\Games\\x")
        );
        assert_eq!((stats.lines, stats.changed, stats.withheld, stats.too_long, stats.panics), (3, 1, 1, 0, 0));
        assert_eq!(stats.hits.ids(), 1);
        // Without the check the line passes as the rules left it.
        let mut out = Vec::new();
        let stats = copy_scrubbed(&s, &mut input.as_bytes(), &mut out, false).unwrap();
        assert_eq!(stats.withheld, 0);
        assert!(String::from_utf8(out).unwrap().contains(&format!("z{a:x}z")));
    }

    #[derive(serde::Deserialize, Debug)]
    #[allow(dead_code)]
    struct Session {
        password: String,
        enabled: bool,
    }

    #[derive(serde::Deserialize, Debug)]
    #[allow(dead_code)]
    struct Doc {
        session: Session,
    }

    #[test]
    fn a_toml_error_carries_no_source_text() {
        // A broken password line (the string never ends).
        let source = "[session]\nenabled = true\npassword = \"hunter2-very-secret\n";
        let e = toml::from_str::<Doc>(source).unwrap_err();
        assert!(e.to_string().contains("hunter2"), "the plain error prints the line: that is the problem");
        let text = toml_error(&e, source);
        assert!(text.starts_with("line 3 column "), "{text}");
        assert!(!text.contains("hunter2") && !text.contains("very") && !text.contains("secret"), "{text}");
        // An unquoted all-digit password: the wrong-type message quotes the value.
        let source = "[session]\npassword = 8675309424242\nenabled = true\n";
        let e = toml::from_str::<Doc>(source).unwrap_err();
        assert!(e.message().contains("8675309424242"));
        let text = toml_error(&e, source);
        assert!(text.starts_with("line 2 column 12: invalid type: integer ..."), "{text}");
        assert!(!text.contains("8675309") && !text.contains("424242"), "{text}");
        // A value of the wrong type that holds an escaped double quote.
        let source = "[session]\npassword = \"long enough\"\nenabled = \"pa\\\"ss tail\"\n";
        let e = toml::from_str::<Doc>(source).unwrap_err();
        let text = toml_error(&e, source);
        assert!(text.starts_with("line 3 column "), "{text}");
        assert!(!text.contains("pa") && !text.contains("ss") && !text.contains("tail"), "{text}");
        // A position that does not fit the text given: the kind alone.
        let text = toml_error(&e, "");
        assert!(!text.starts_with("line "), "{text}");
        assert!(!text.contains("tail"), "{text}");
    }

    #[test]
    fn byte_dump_ids_follow_their_byte_order() {
        let a = id(0x0A0B_0C0D);
        let s = keyed();
        let tag = peer_tag_with(&KEY_A, a);
        let little = scrub(&s, &le_dump(a, " "));
        let big = scrub(&s, &be_dump(a, " "));
        assert_eq!(little, format!(".. .. .. .. 01 00 10 01 <{tag}>"));
        assert_eq!(big, format!("01 10 00 01 .. .. .. .. <{tag}>"));
        // Without a key nothing is inserted: the dots already say it.
        let mask = Scrubber::shapes(Tags::Mask);
        assert_eq!(scrub(&mask, &le_dump(a, " ")), ".. .. .. .. 01 00 10 01");
        assert_eq!(scrub(&mask, &be_dump(a, " ")), "01 10 00 01 .. .. .. ..");
    }

    #[test]
    fn env_values_that_are_no_folder_are_left_out() {
        let s = Scrubber::with_env_values(Tags::Mask, &[("%A%", "C:\\"), ("%B%", "C:"), ("%C%", "short"), ("%D%", "nosepatall"), ("%E%", "")]);
        assert_eq!(s.literal_count(), 0);
        let s = Scrubber::with_env_values(Tags::Mask, &[("%A%", "D:/Data/Me//")]);
        assert_eq!(s.literal_count(), 1);
        assert_eq!(scrub(&s, "in d:\\data\\ME\\x and D:\\Data\\Mel"), "in %A%\\x and D:\\Data\\Mel");
    }

    /// What a line costs (not a pass/fail test: it prints). Run it optimised:
    /// `cargo test --offline --release -p unseamless-core scrub_cost -- --ignored --nocapture`.
    /// The lines are the shapes a run log is made of: mostly clean, some with a tag or a masked dump.
    #[test]
    #[ignore = "prints the scrubber's cost per line; run it with --release"]
    fn scrub_cost_per_line() {
        let profile = users("C", "Some Body", "");
        let roaming = format!("{profile}\\AppData\\Roaming");
        let mut s = Scrubber::with_env_values(Tags::Key(KEY_A), &[("%APPDATA%", &roaming), ("%USERPROFILE%", &profile)]);
        s.add_secret_literal("0123456789abcdef0123456789abcdef", "<lobby-token>");
        let lines = [
            "2026-12-04T10:00:00.1234567+01:00 [INFO] flag_sync: map flag 1042369000 on from the host (held 0, sent 12, seen 4411)".to_string(),
            "2026-12-04T10:00:00.1234567+01:00 [INFO] net: +12 ms read 0x36 player-data from peer-k1a2b3c4d 24 B [.. .. .. .. 01 00 10 01 <peer-k1a2b3c4d>] (lobby Host protocol 6)".to_string(),
            "2026-12-04T10:00:00.1234567+01:00 [DEBUG] session-probe: stall-B poll — session=0x7ff4a2c01000 state(+0x3cc)=2 state2(+0x3d0)=0 pending_conn_span=0x0B".to_string(),
            "2026-12-04T10:00:00.1234567+01:00 [INFO] solo_rules: 'near_bits' ready, applied at 0x140400DC9: [48, 8b, c4, 57, 41, 54, 41, 55]".to_string(),
            "lines              = 441".to_string(),
            format!("2026-12-04T10:00:00.1234567+01:00 [INFO] logging at DEBUG -> {profile}\\Games\\run\\unseamless-coop\\logs\\unseamless_coop-1-2.log"),
        ];
        let rounds = 50_000;
        let mut out = Vec::with_capacity(512);
        let mut hits = Hits::default();
        let started = std::time::Instant::now();
        for _ in 0..rounds {
            for line in &lines {
                out.clear();
                contained_line_bytes(&s, line.as_bytes(), &mut out, &mut hits);
            }
        }
        let scrubbed = started.elapsed();
        let started = std::time::Instant::now();
        let mut objections = 0u32;
        for _ in 0..rounds {
            for line in &lines {
                objections += u32::from(objection(line.as_bytes()).is_some());
            }
        }
        let checked = started.elapsed();
        let count = (rounds * lines.len()) as u128;
        println!(
            "scrub: {} ns a line, check: {} ns a line ({count} lines, {} path hits, {objections} objections)",
            scrubbed.as_nanos() / count,
            checked.as_nanos() / count,
            hits.paths
        );
        assert_eq!(hits.paths as usize, rounds);
    }

    /// Spec 2026-12-07b/04 item 4: a character name the upload's scrubber knows becomes its keyed tag (the same tag
    /// under the same key, another under another), counted apart; `<character>` without a key. Made-up names only.
    #[test]
    fn character_names_become_tags() {
        let mut s = keyed();
        assert!(s.add_character_name("Vyke Tarn"));
        assert!(s.add_character_name("  Rowan "), "trimmed");
        assert!(!s.add_character_name("Rowan"), "known");
        assert!(!s.add_character_name("Q"), "one letter would mask that letter everywhere");
        assert!(!s.add_character_name(""));
        assert_eq!(s.name_count(), 2);
        let tag = char_tag_with(&KEY_A, "Vyke Tarn");
        assert!(tag.starts_with("char-") && tag.len() == 13, "{tag}");
        assert_eq!(tag, char_tag_with(&KEY_A, "Vyke Tarn"), "the same name, the same tag");
        assert_ne!(tag, char_tag_with(&KEY_B, "Vyke Tarn"), "another key");
        assert_ne!(tag, char_tag_with(&KEY_A, "Rowan"), "another name");
        let mut hits = Hits::default();
        let line = s.line("revive_players: Vyke Tarn's copy is drawn again; Rowan accepted (Rowan)", &mut hits).into_owned();
        assert_eq!(
            line,
            format!("revive_players: {tag}'s copy is drawn again; {r} accepted ({r})", r = char_tag_with(&KEY_A, "Rowan"))
        );
        assert_eq!(hits.names, 3);
        assert_eq!(hits.total(), 3, "a masked name counts as a change");
        // Without a key: the fixed text.
        let mut masked = Scrubber::shapes(Tags::Mask);
        masked.add_character_name("Rowan");
        assert_eq!(scrub(&masked, "from Rowan"), "from <character>");
        // A scrubber with no names (the run log's sink) leaves them.
        assert_eq!(scrub(&keyed(), "from Rowan"), "from Rowan");
        // The other rules still run before it.
        let a = id(0x1234_5678);
        assert_eq!(scrub(&s, &format!("Rowan {a}")), format!("{} {}", char_tag_with(&KEY_A, "Rowan"), peer_tag_with(&KEY_A, a)));
        // The mod log's name lines are read back, each name once, the terminator left out.
        let log = format!("x\r\n2026Z [INFO] {NAME_LINE}Vyke Tarn\r\ny\n[INFO] {NAME_LINE}Rowan\n[INFO] {NAME_LINE}Rowan\n{NAME_LINE}Q\n");
        assert_eq!(names_in_log(log.as_bytes()), vec!["Vyke Tarn".to_string(), "Rowan".to_string()]);
        assert!(names_in_log(b"no names here\n").is_empty());
    }

    /// Spec 2026-12-07b/04 item 4: whole words only. A name inside a longer word (letters, digits, `_` or a non-ASCII
    /// letter on either side) is left; punctuation, spaces and the line's ends count as word ends.
    #[test]
    fn a_name_inside_a_longer_word_is_left() {
        let mut s = keyed();
        s.add_character_name("Ash");
        let tag = char_tag_with(&KEY_A, "Ash");
        assert_eq!(scrub(&s, "Ashen Ash Ash_x xAsh Ash9 Ash's Ash"), format!("Ashen {tag} Ash_x xAsh Ash9 {tag}'s {tag}"));
        assert_eq!(scrub(&s, "\u{e9}Ash Ash\u{e9}"), "\u{e9}Ash Ash\u{e9}");
        assert_eq!(scrub(&s, "[Ash]"), format!("[{tag}]"));
        // The longer of two overlapping names wins.
        s.add_character_name("Ash Tree");
        assert_eq!(scrub(&s, "Ash Tree"), char_tag_with(&KEY_A, "Ash Tree"));
        // The process list: masked in what leaves, with its count.
        let mut hits = Hits::default();
        assert!(learn_character_name("Zelphine Quorr").is_some());
        assert!(learn_character_name("Zelphine Quorr").is_none(), "learned once");
        assert!(learned_name_count() >= 1);
        let out = mask_learned_names("Zelphine Quorr joined; Zelphine Quorrs stays", &mut hits);
        assert!(out.starts_with("char-") && out.ends_with("joined; Zelphine Quorrs stays"), "{out}");
        assert_eq!(hits.names, 1);
    }
}
