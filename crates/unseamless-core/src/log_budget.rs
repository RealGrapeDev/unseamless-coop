//! docs/plans/2026-12-08/14-smaller-logs-and-missing-probes.md (live switch `log_budgets`, 178; PORT item 156): the
//! log's caps of build 25 and the proof lines they must never cut (pure).
//!
//! Build 24's host log ran at 291 KB a minute (10.8-11.05 MB in 38 minutes). The cuts here are each a counted or
//! rate-limited family: the trace windows (1000 lines a window, 100 a message type, the side channel's tag 0x55
//! counted), the combat messages that no proof reads (500 a boss fight, 100 a load outside one), the 2 s lines
//! written on change or every 30 s, the talk questions (100 a load), outside a session one world condition's lines (2 a
//! load, 50 a load in all), one SpEffect pair's lines (2 a load, 4 entities an effect), one flag's lines (2 a load), the
//! census and the door-prompt finder outside a session (every 30 s). Each counted cap writes one line when it is
//! reached ([`cap_line`]).
//!
//! [`PROOF_LINES`] is research R1's table: every "Proof from normal play" line of the plans 2026-12-08, 2026-12-07c and
//! 2026-12-07 (combat), as the line starts in the log. `no_proof_line_is_capped` checks that none of them falls in a
//! cap that could cut it: a proof line is either in no capped family, exempted from its family (`Cap::exempt`), or in a
//! family whose cap always lets the first line of each key through (`Rule::keeps_first`).

use std::collections::HashMap;
use std::hash::Hash;

/// What a counted cap counts over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Per {
    /// One trace window (net_trace's `detail_for`).
    Window,
    /// One boss fight (combat_watch's scope).
    Fight,
    /// One load (`world_load::seq`).
    Load,
    /// The whole game run.
    Session,
}

impl Per {
    /// The cap line's word (pure).
    pub fn word(self) -> &'static str {
        match self {
            Per::Window => "window",
            Per::Fight => "fight",
            Per::Load => "load",
            Per::Session => "session",
        }
    }
}

/// How a family is limited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// At most `n` lines of the family per scope (0: counted, never traced).
    Lines { n: u32, per: Per },
    /// At most `n` lines per key (a flag, a condition, an effect and entity) per scope.
    PerKey { n: u32, per: Per },
    /// Written when its key changes, else at most every `secs` seconds (the counts in between are summed).
    Steady { secs: u32 },
    /// In a session every line; outside one at most one line every `secs` seconds.
    OutOfSession { secs: u32 },
}

impl Rule {
    /// Whether the cap always writes the first line of each key (pure): a per-key cap does, an out-of-session gate
    /// cuts nothing in a session (every proof of these plans is read in a session), and a session cap writes the
    /// session's first lines (the crit probe's proof is its lines at the first throw).
    pub fn keeps_first(self) -> bool {
        matches!(self, Rule::PerKey { .. } | Rule::OutOfSession { .. } | Rule::Lines { per: Per::Session, n: 1.. })
    }
}

/// One capped family: its words in the cap line, how its lines start (`prefix`, and `contains` when only some of
/// them are capped), what limits it, and the lines of the family it never cuts (`exempt`: a line containing one).
#[derive(Clone, Copy, Debug)]
pub struct Cap {
    pub what: &'static str,
    pub prefix: &'static str,
    pub contains: &'static str,
    pub rule: Rule,
    pub exempt: &'static [&'static str],
}

/// The trace window's own lines (net_trace, build 24: 3000).
pub const TRACE_WINDOW_LINES: u32 = 1000;
/// One message type's lines in one trace window; past it the type is counted in the window's summary.
pub const TRACE_TYPE_LINES: u32 = 100;
/// The side channel's frame tag that is counted, never traced (one frame per message of ours: 1.9 MB of the host's
/// build 24 trace).
pub const SIDE_COUNTED_TAG: u8 = 0x55;
/// The combat messages no proof reads (0x46, 0x47, 0x57, 0x30): lines per boss fight, and per load outside one.
pub const COMBAT_OTHER_FIGHT_LINES: u32 = 500;
pub const COMBAT_OTHER_LOAD_LINES: u32 = 100;
/// The combat message types a proof reads (combat 01 P2/P3: the hit records 0x0F and 0x15 and the 0x1C after a hit;
/// combat 05: the riposte 0x12): they keep build 24's budget.
pub const COMBAT_PROOF_TYPES: [u8; 4] = [0x0F, 0x15, 0x12, 0x1C];
/// The 2 s lines' slow interval.
pub const STEADY_SECS: u32 = 30;
/// Talk questions per load, and per talk window (build 24: 400 and 300).
pub const TALK_LOAD_LINES: u32 = 100;
pub const TALK_WINDOW_LINES: u32 = 100;
/// One world condition's lines (kind, event, operands, block) per load outside a session (review: in a session every
/// change is written; a proof is often a key's third or later change of a load).
pub const CONDITION_KEY_LINES: u32 = 2;
/// World-condition lines per load outside a session (the game's own solo scripts).
pub const CONDITION_SOLO_LINES: u32 = 50;
/// One (SpEffect, entity) pair's lines per load (its first line and one count line).
pub const EFFECT_PAIR_LINES: u32 = 2;
/// The entities of one SpEffect that get their own lines per load.
pub const EFFECT_ENTITIES: u32 = 4;
/// One event flag's `flag:` lines per load, and one temp flag's reset-watch lines per load.
pub const FLAG_LINES: u32 = 2;
pub const TEMP_FLAG_LINES: u32 = 2;
/// The crit co-op probe's lines per session (decision 3).
pub const CRIT_LINES: u32 = 50;
/// The crit co-op probe's lines for a stretch outside a session (review: solo crits before a join had used up the
/// session's 50; a session gets its own).
pub const CRIT_SOLO_LINES: u32 = 10;

/// Decision 1's caps (the plan's table), by family.
pub const CAPS: [Cap; 18] = [
    Cap { what: "side-channel tag 0x55 traces", prefix: "net: +", contains: "side channel", rule: Rule::Lines { n: 0, per: Per::Window }, exempt: &[] },
    Cap { what: "trace lines of one message type", prefix: "net: +", contains: "", rule: Rule::Lines { n: TRACE_TYPE_LINES, per: Per::Window }, exempt: &[] },
    Cap { what: "trace lines", prefix: "net: +", contains: "", rule: Rule::Lines { n: TRACE_WINDOW_LINES, per: Per::Window }, exempt: &[] },
    Cap {
        what: "combat messages no proof reads",
        prefix: "combat: msg ",
        contains: "",
        rule: Rule::Lines { n: COMBAT_OTHER_FIGHT_LINES, per: Per::Fight },
        exempt: &[" 0x0f ", " 0x15 ", " 0x12 ", " 0x1c "],
    },
    Cap {
        what: "combat messages no proof reads (outside a boss fight)",
        prefix: "combat: msg ",
        contains: "",
        rule: Rule::Lines { n: COMBAT_OTHER_LOAD_LINES, per: Per::Load },
        exempt: &[" 0x0f ", " 0x15 ", " 0x12 ", " 0x1c "],
    },
    Cap { what: "per-member message counts", prefix: "net: messages ", contains: "", rule: Rule::Steady { secs: STEADY_SECS }, exempt: &[] },
    Cap { what: "side-channel state", prefix: "net: side channel to ", contains: "", rule: Rule::Steady { secs: STEADY_SECS }, exempt: &[] },
    Cap {
        what: "hook timing",
        prefix: "net_watch: hooks over 2 s",
        contains: "",
        rule: Rule::Steady { secs: STEADY_SECS },
        exempt: &["frame(s) of 250 ms or more"],
    },
    Cap { what: "talk questions", prefix: "solo_rules: condition #t", contains: "", rule: Rule::Lines { n: TALK_LOAD_LINES, per: Per::Load }, exempt: &[] },
    Cap {
        what: "world-condition lines outside a session",
        prefix: "solo_rules: condition #",
        contains: "[Some(None)]",
        rule: Rule::Lines { n: CONDITION_SOLO_LINES, per: Per::Load },
        exempt: &[],
    },
    Cap {
        what: "lines of one world condition outside a session",
        prefix: "solo_rules: condition #",
        contains: "[Some(None)]",
        rule: Rule::PerKey { n: CONDITION_KEY_LINES, per: Per::Load },
        exempt: &[],
    },
    Cap { what: "lines of one SpEffect on one entity", prefix: "solo_rules: SpEffect ", contains: "", rule: Rule::PerKey { n: EFFECT_PAIR_LINES, per: Per::Load }, exempt: &[] },
    Cap { what: "entities of one SpEffect", prefix: "solo_rules: SpEffect ", contains: "", rule: Rule::PerKey { n: EFFECT_ENTITIES, per: Per::Load }, exempt: &[] },
    Cap { what: "lines of one flag", prefix: "flag: ", contains: "] tag kind", rule: Rule::PerKey { n: FLAG_LINES, per: Per::Load }, exempt: &[] },
    Cap { what: "reset-watch lines of one temp flag", prefix: "flag_sync: temp flag ", contains: "", rule: Rule::PerKey { n: TEMP_FLAG_LINES, per: Per::Load }, exempt: &[] },
    Cap { what: "world-character census", prefix: "presence-probe: world characters", contains: "", rule: Rule::Steady { secs: STEADY_SECS }, exempt: &[] },
    Cap { what: "door-prompt finder lines", prefix: "objact_watch: L", contains: "finder", rule: Rule::OutOfSession { secs: STEADY_SECS }, exempt: &[] },
    Cap { what: "crit co-op probe lines", prefix: "crit_coop: crit on ", contains: "", rule: Rule::Lines { n: CRIT_LINES, per: Per::Session }, exempt: &[] },
];

/// The first cap whose family a log line (its text after the level) belongs to and that does not exempt it (pure).
pub fn family_of(line: &str) -> Option<&'static Cap> {
    CAPS.iter().find(|c| {
        line.starts_with(c.prefix) && (c.contains.is_empty() || line.contains(c.contains)) && !c.exempt.iter().any(|e| line.contains(e))
    })
}

/// The one line a cap writes when it is reached (pure).
pub fn cap_line(what: &str, n: u32, per: Per) -> String {
    format!("log_budgets: {what} capped at {n} for this {}", per.word())
}

/// What one line of a counted family does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    /// Write it.
    Write,
    /// The first line over the cap: write the cap line instead (once per scope).
    Cap,
    /// Write nothing (counted).
    Skip,
}

/// A family's lines per scope (a window, a fight, a load, the session; any number naming it).
#[derive(Default, Debug)]
pub struct Lines {
    scope: u64,
    used: u32,
    said: bool,
}

impl Lines {
    /// One line in `scope` under `max` (pure). A new scope starts at 0.
    pub fn admit(&mut self, scope: u64, max: u32) -> Admit {
        if scope != self.scope {
            *self = Lines { scope, used: 0, said: false };
        }
        if self.used < max {
            self.used += 1;
            return Admit::Write;
        }
        if self.said {
            Admit::Skip
        } else {
            self.said = true;
            Admit::Cap
        }
    }

    /// The lines written in the current scope.
    pub fn used(&self) -> u32 {
        self.used
    }
}

/// A family's lines per key per scope; the family's cap line once per scope (the first key that reaches its cap).
#[derive(Debug)]
pub struct PerKey<K> {
    scope: u64,
    counts: HashMap<K, u32>,
    said: bool,
}

impl<K> Default for PerKey<K> {
    fn default() -> Self {
        PerKey { scope: 0, counts: HashMap::new(), said: false }
    }
}

/// Keys remembered per scope; past it a new key is written uncounted (memory stays bounded; the scope's next start
/// clears it).
pub const KEYS_MAX: usize = 8192;

impl<K: Hash + Eq> PerKey<K> {
    /// One line of `key` in `scope` under `max` lines per key (pure).
    pub fn admit(&mut self, scope: u64, key: K, max: u32) -> Admit {
        if scope != self.scope {
            self.scope = scope;
            self.counts.clear();
            self.said = false;
        }
        let full = self.counts.len() >= KEYS_MAX;
        let n = match self.counts.get_mut(&key) {
            Some(n) => n,
            None if full => return Admit::Write,
            None => self.counts.entry(key).or_insert(0),
        };
        if *n < max {
            *n += 1;
            return Admit::Write;
        }
        if self.said {
            Admit::Skip
        } else {
            self.said = true;
            Admit::Cap
        }
    }

    /// Whether `key` already wrote a line in `scope` (pure).
    pub fn known(&self, scope: u64, key: &K) -> bool {
        scope == self.scope && self.counts.contains_key(key)
    }
}

/// A line written on change of its key, else at most every `secs` seconds (pure).
#[derive(Default, Debug)]
pub struct Steady {
    last: Option<(u64, f64)>,
}

impl Steady {
    /// Whether a line with `key` at `now` (seconds, any monotonic origin) is due; a due line is noted as written.
    pub fn due(&mut self, key: u64, now: f64, secs: u32) -> bool {
        let due = match self.last {
            None => true,
            Some((k, at)) => k != key || now - at >= f64::from(secs) || now < at,
        };
        if due {
            self.last = Some((key, now));
        }
        due
    }

    /// Forget the last line (a session ended: the next line is written at once).
    pub fn reset(&mut self) {
        self.last = None;
    }
}

/// Whether an out-of-session gated line is written (pure): every line in a session; outside one, on the gate's slow
/// interval.
pub fn out_of_session_due(gate: &mut Steady, in_session: bool, now: f64, secs: u32) -> bool {
    in_session || gate.due(0, now, secs)
}

/// Whether a combat message type counts against the "no proof reads it" budget (pure).
pub fn combat_other(kind: u8) -> bool {
    !COMBAT_PROOF_TYPES.contains(&kind)
}

/// The cap of the combat messages no proof reads in the current scope (pure).
pub fn combat_other_max(fight: bool) -> (u32, Per) {
    if fight { (COMBAT_OTHER_FIGHT_LINES, Per::Fight) } else { (COMBAT_OTHER_LOAD_LINES, Per::Load) }
}

/// The side-channel state line's key (pure): the number after `state ` at the start of the link's description (the
/// ping, quality and rates change every line), 0 when the text has none.
pub fn link_state_key(describe: &str) -> u64 {
    describe
        .strip_prefix("state ")
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|n| n.parse::<i64>().ok())
        .map_or(0, |n| n as u64)
}

/// One proof line of R1: the spec, the line's start as it is written to the log.
#[derive(Clone, Copy, Debug)]
pub struct Proof {
    pub spec: &'static str,
    pub line: &'static str,
}

/// R1: the proof lines of the plans 2026-12-08 (specs 01-14), 2026-12-07c (01-11) and 2026-12-07 (combat 01-05), as
/// their lines start (the text after the level). Lines of later specs whose exact words their copies choose are given
/// by their spec's log-line heading.
pub const PROOF_LINES: &[Proof] = &[
    Proof { spec: "12-08/01", line: "boss_clear: P2 skip byte 1, same object yes" },
    Proof { spec: "12-08/01", line: "boss_clear: P1 cleared" },
    Proof { spec: "12-08/01", line: "boss_clear: P3 death steps" },
    Proof { spec: "12-08/01", line: "boss_clear: P4 stall" },
    Proof { spec: "12-08/02", line: "boss_clear: the kill closed this session to joiners (+0x18 1 -> 0); opened again for the kept session" },
    Proof { spec: "12-08/02", line: "session_probe: roster add - SM +0x0C 0 +0x18 0 +0x250 0, entry +0xE9 0" },
    Proof { spec: "12-08/02", line: "session_probe: member state" },
    Proof { spec: "12-08/03", line: "horse_watch: ride end of peer-k1" },
    Proof { spec: "12-08/03", line: "copy_flip start" },
    Proof { spec: "12-08/03", line: "copy_flip: correction stopped" },
    Proof { spec: "12-08/04", line: "boss_intro: event 1 2002[3] cutscene 1: walker host (own body); here near 3.0 m" },
    Proof { spec: "12-08/04", line: "boss_intro: event 1 index 3: world test answered another world (walker peer-k1) - no warp" },
    Proof { spec: "12-08/04", line: "boss_intro: skip prompt given to this walker for 1" },
    Proof { spec: "12-08/04", line: "boss_intro: far fight 1 blocks 0x0: granted to peer-k1" },
    Proof { spec: "12-08/04", line: "boss_intro: far fight 1 ended kill - blocks back to the host" },
    Proof { spec: "12-08/04", line: "flag: 1 on [Emevd] tag kind 2  caller rva 0x0 world 0" },
    Proof { spec: "12-08/04", line: "solo_rules: world reset deferred (following the host's rest) - this game's own boss fight is on" },
    Proof { spec: "12-08/04", line: "boss_rules: hold check - peer-k1 alive n, in this fight y" },
    Proof { spec: "12-08/04", line: "boss_rules: absent-fight wipe confirmed" },
    Proof { spec: "12-08/05", line: "combat: parry claim 1 sent (enemy 0x1, anim 1, T) answered applied" },
    Proof { spec: "12-08/05", line: "combat: parry claim 1 from peer-k1 applied: enemy 0x1, play at apply 1" },
    Proof { spec: "12-08/05", line: "combat: copy parry left to peer-k1 (enemy 0x1, anim 1, copy parry anim age 1)" },
    Proof { spec: "12-08/06", line: "summons: stone 1 set by talk ESD 2000 (command 122) - was 0" },
    Proof { spec: "12-08/06", line: "summons: own summon request goods 1 -> 1, free entries 1, own 0, copies 0" },
    Proof { spec: "12-08/07", line: "sign_watch: read as charted (13 sites)" },
    Proof { spec: "12-08/07", line: "sign_summon: request 1 from peer-k1 -> summoned" },
    Proof { spec: "12-08/08", line: "melina_mirror: placed here by the game" },
    Proof { spec: "12-08/08", line: "melina_mirror: placed as on peer-k1's game via block" },
    Proof { spec: "12-08/09", line: "game_banner: request id 1 by the game (caller rva 0x0: EMEVD) -> banner" },
    Proof { spec: "12-08/09", line: "grace_banner: flag 1 (place) from peer-k1 source(here) 1 near dist 1 m chunk same" },
    Proof { spec: "12-08/09", line: "net_trace: 0x0e in peer-k1: family 0x36 id 4050 (0xfd2) arg1 1 arg2 1" },
    Proof { spec: "12-08/09", line: "boss_banner: peer-k1's kill of entity 1 (type 1, via 0x0e) -> near: own banner here" },
    Proof { spec: "12-08/10", line: "door_watch: memory checks so far: 1 asked of the OS" },
    Proof { spec: "12-08/10", line: "world_mirror: first answer after the join" },
    Proof { spec: "12-08/10", line: "world_mirror: per-world layout unproven - the mirror stands down (probes only)" },
    Proof { spec: "12-08/11", line: "flag_sync: co-op writes saved (1 flags since 1 s; answer 1, request byte 0 -> 1)" },
    Proof { spec: "12-08/11", line: "flag_sync: first load of a new run - 0 of 1 co-op flags re-applied" },
    Proof { spec: "12-08/12", line: "pass time: the guest's menu set 01:00:00 (caller rva 0x0) - forwarded" },
    Proof { spec: "12-08/12", line: "world_time: applied" },
    Proof { spec: "12-08/13", line: "respawn_target: sent this player's place: alive false (held)" },
    Proof { spec: "12-08/13", line: "boss_rules: wipe" },
    Proof { spec: "12-08/13", line: "flag_sync: grace list missing" },
    Proof { spec: "12-08/14", line: "crit co-op enabled (every enemy set, during crits only)" },
    Proof { spec: "12-08/14", line: "crit_coop: crit on cid 1 (chr type 5) (thrown): set chr_sets[1], status 4 update 2, flag 0x8 (bit 3 up) - acted" },
    Proof { spec: "07c/01", line: "session-probe: standup manager refused P2P session request #1 from peer-k1" },
    Proof { spec: "07c/01", line: "session-probe: pings around link end: #3 " },
    Proof { spec: "07c/02", line: "door_watch: X12 is on - the guest's 9005800 keeps the game's answers" },
    Proof { spec: "07c/02", line: "solo_feel: guest fog follow: 9005801 yes" },
    Proof { spec: "07c/02", line: "cutscene_watch: bank-2002 2002[3]" },
    Proof { spec: "07c/02", line: "solo_rules: condition #1 [Some(Client)] is my world (operand 1) from event 1 slot 0 -> 1" },
    Proof { spec: "07c/03", line: "boss_start: boss start by another player started" },
    Proof { spec: "07c/03", line: "boss_rules: fight on (a boss bar of this area)" },
    Proof { spec: "07c/04", line: "boss_watch: boss 0x1 anim 1 hp 1/1 target peer copy #1" },
    Proof { spec: "07c/04", line: "boss_retarget: cleared and replanned" },
    Proof { spec: "07c/04", line: "guest_in_battle: kept in battle" },
    Proof { spec: "07c/04", line: "stamina_watch: regen" },
    Proof { spec: "07c/05", line: "boss_rules: wipe owed" },
    Proof { spec: "07c/05", line: "grace_gate: input closed" },
    Proof { spec: "07c/06", line: "items: award lot 1 mode 0/0 caller eldenring+0x0 - before: x; after: y" },
    Proof { spec: "07c/06", line: "items: dialog closed after one press" },
    Proof { spec: "07c/07", line: "talk_sync: playing the other player's talk 1 (line 1) here (talk script 0x1, ESD 3000 block 0x0)" },
    Proof { spec: "07c/07", line: "melina_mirror: peer-k1 has Melina (ESD 1 block 0x0) - armed this game's controller" },
    Proof { spec: "07c/08", line: "draw_watch: L1 g1 2005[3] event 10003700 slot 0 block 0x0 args 10001700,1" },
    Proof { spec: "07c/08", line: "world_mirror: group 10009 on bits" },
    Proof { spec: "07c/09", line: "revive_players: path full" },
    Proof { spec: "07c/10", line: "sign_watch: sign_view host shows y forced y" },
    Proof { spec: "07c/11", line: "net: this game had 1 frame(s) of 25 ms or more outside cutscenes in the last 2.0 s, the longest 30 ms" },
    Proof { spec: "07c/11", line: "door_watch: slowest OS query in the last 10 s: 1.0 ms at a.rs:1 for 0x1 (x); 1 asks skipped by the frame budget" },
    Proof { spec: "07/01", line: "combat: hit 1 ms (shared clock) - own player by enemy 0x1 (copy): table 1; sent nothing" },
    Proof { spec: "07/01", line: "combat: msg 1 ms (shared clock) read 0x0f 40 B from peer-k1 [00]" },
    Proof { spec: "07/01", line: "combat: msg 1 ms (shared clock) sent 0x1c 40 B to peer-k1 [00]" },
    Proof { spec: "07/02", line: "combat_caps: hello sent (can: fast enemy sync)" },
    Proof { spec: "07/03", line: "enemy_sync: on (every game can)" },
    Proof { spec: "07/05", line: "combat: msg 1 ms (shared clock) read 0x12 40 B from peer-k1 [00]" },
];

#[cfg(test)]
mod tests {
    use super::*;

    /// R1 (decision 2): no proof line of these plans falls in a cap that could cut it.
    #[test]
    fn no_proof_line_is_capped() {
        for p in PROOF_LINES {
            if let Some(cap) = family_of(p.line) {
                assert!(cap.rule.keeps_first(), "{} proof line {:?} is under the cap {:?}", p.spec, p.line, cap.what);
            }
        }
        // Review: a proof line that is a key's Nth change (the 07c/02 fog verdicts of 9005800 / 9005801, a door's
        // own-world answer) is in no capped family in a session: only a first-line guarantee would not be enough.
        for p in PROOF_LINES.iter().filter(|p| p.line.starts_with("solo_rules: condition #") && !p.line.contains("[Some(None)]")) {
            assert!(family_of(p.line).is_none(), "{} proof line {:?} is capped", p.spec, p.line);
        }
        // The combat proof types are exempted by name and by type.
        for t in COMBAT_PROOF_TYPES {
            assert!(!combat_other(t));
        }
        for t in [0x46u8, 0x47, 0x57, 0x30] {
            assert!(combat_other(t));
        }
    }

    /// The table names each family as the plan's decision 1 does, and its lines land in the family meant.
    #[test]
    fn lines_find_their_family() {
        let fam = |l: &str| family_of(l).map(|c| c.what);
        assert_eq!(fam("net: +12 ms side channel sent tag 0x55 24 B to peer-k1 [55]"), Some("side-channel tag 0x55 traces"));
        assert_eq!(fam("net: +12 ms sent 0x36 world info 80 B to peer-k1 [00]"), Some("trace lines of one message type"));
        assert_eq!(fam("combat: msg 1 ms (shared clock) sent 0x47 40 B to peer-k1 [00]"), Some("combat messages no proof reads"));
        assert_eq!(fam("combat: msg 1 ms (shared clock) sent 0x0f 40 B to peer-k1 [00]"), None);
        assert_eq!(fam("net_watch: hooks over 2 s — session read 1 calls 1 µs (max 1.0 µs)"), Some("hook timing"));
        assert_eq!(fam("net_watch: hooks over 2 s — no calls; 1 frame(s) of 250 ms or more in it"), None);
        assert_eq!(fam("solo_rules: condition #t5 [Some(Host)] talk question (x) from y -> 0"), Some("talk questions"));
        assert_eq!(fam("solo_rules: condition #5 [Some(None)] is my world (now) (x) from y -> 0"), Some("world-condition lines outside a session"));
        assert_eq!(fam("solo_rules: condition #5 [Some(Host)] is my world (now) (x) from y -> 0"), None, "in a session: not capped");
        assert_eq!(fam("flag: 100 on [Emevd] tag kind 2  caller rva 0x1 world 0"), Some("lines of one flag"));
        assert_eq!(fam("flag: item lot 1 awarded by an event script"), None);
        assert_eq!(fam("objact_watch: L0 finder inputs (held 1 s): x"), Some("door-prompt finder lines"));
        assert_eq!(fam("objact_watch: L2 use here: entry index 1"), None);
        for c in CAPS {
            assert!(!c.what.is_empty() && !c.prefix.is_empty());
        }
    }

    #[test]
    fn a_cap_line_names_its_family_its_number_and_its_scope() {
        assert_eq!(cap_line("talk questions", 100, Per::Load), "log_budgets: talk questions capped at 100 for this load");
        assert_eq!(cap_line("combat messages", 500, Per::Fight), "log_budgets: combat messages capped at 500 for this fight");
        assert_eq!(Per::Window.word(), "window");
        assert_eq!(Per::Session.word(), "session");
    }

    /// A counted family writes `max` lines a scope, then one cap line, then nothing; a new scope starts over.
    #[test]
    fn lines_cap_once_per_scope() {
        let mut l = Lines::default();
        assert_eq!(l.admit(1, 2), Admit::Write);
        assert_eq!(l.admit(1, 2), Admit::Write);
        assert_eq!(l.admit(1, 2), Admit::Cap);
        assert_eq!(l.admit(1, 2), Admit::Skip);
        assert_eq!(l.used(), 2);
        assert_eq!(l.admit(2, 2), Admit::Write, "a new load starts over");
        let mut counted = Lines::default();
        assert_eq!(counted.admit(1, 0), Admit::Cap, "a counted family says so once");
        assert_eq!(counted.admit(1, 0), Admit::Skip);
    }

    /// Each key has its own `max` a scope; the family's cap line is written once a scope; a key's first line always
    /// passes (what `Rule::keeps_first` promises).
    #[test]
    fn per_key_keeps_every_keys_first_lines() {
        let mut k = PerKey::default();
        assert_eq!(k.admit(1, 7u32, 2), Admit::Write);
        assert_eq!(k.admit(1, 7, 2), Admit::Write);
        assert_eq!(k.admit(1, 7, 2), Admit::Cap);
        assert_eq!(k.admit(1, 7, 2), Admit::Skip);
        assert_eq!(k.admit(1, 8, 2), Admit::Write, "another key's first line passes");
        assert_eq!(k.admit(1, 8, 2), Admit::Write);
        assert_eq!(k.admit(1, 8, 2), Admit::Skip, "one cap line per scope for the family");
        assert!(k.known(1, &8) && !k.known(2, &8));
        assert_eq!(k.admit(2, 7, 2), Admit::Write, "a new load starts over");
    }

    /// A key map at [`KEYS_MAX`] writes a new key's lines uncounted rather than growing.
    #[test]
    fn per_key_memory_stays_bounded() {
        let mut k = PerKey::default();
        for i in 0..KEYS_MAX as u32 {
            assert_eq!(k.admit(1, i, 1), Admit::Write);
        }
        assert_eq!(k.admit(1, u32::MAX, 1), Admit::Write);
        assert_eq!(k.admit(1, u32::MAX, 1), Admit::Write, "not remembered");
        assert_eq!(k.counts.len(), KEYS_MAX);
    }

    /// The 2 s lines: written at once, on a key change, and every 30 s; a clock that went back writes.
    #[test]
    fn steady_lines_on_change_or_every_30_s() {
        let mut s = Steady::default();
        assert!(s.due(3, 0.0, 30));
        assert!(!s.due(3, 2.0, 30));
        assert!(!s.due(3, 29.9, 30));
        assert!(s.due(3, 30.0, 30));
        assert!(s.due(4, 32.0, 30), "a change writes at once");
        assert!(!s.due(4, 34.0, 30));
        assert!(s.due(4, 1.0, 30), "a clock that went back");
        s.reset();
        assert!(s.due(4, 2.0, 30));
    }

    #[test]
    fn out_of_session_lines_every_30_s_only() {
        let mut g = Steady::default();
        assert!(out_of_session_due(&mut g, true, 0.0, 30));
        assert!(out_of_session_due(&mut g, false, 1.0, 30));
        assert!(!out_of_session_due(&mut g, false, 2.0, 30));
        assert!(out_of_session_due(&mut g, true, 3.0, 30), "in a session every line");
        assert!(out_of_session_due(&mut g, false, 31.5, 30));
    }

    #[test]
    fn combat_budget_by_fight() {
        assert_eq!(combat_other_max(true), (500, Per::Fight));
        assert_eq!(combat_other_max(false), (100, Per::Load));
    }

    #[test]
    fn the_link_line_is_keyed_by_its_state() {
        assert_eq!(link_state_key("state 3 ping 78 ms quality here -1.00"), 3);
        assert_eq!(link_state_key("state -1 ping 0 ms"), u64::MAX);
        assert_eq!(link_state_key("nothing"), 0);
    }
}
