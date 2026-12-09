//! Gold (NPC) summon signs for the session guest: the pure decisions behind the cdylib's `sign_watch.rs`
//! (docs/plans/2026-12-07c/10-gold-signs-for-the-guest.md, live switch `guest_npc_signs`, PORT item 135).
//!
//! Owner: "The guest still cannot see the gold summon signs." Static analysis of 2.7.2.0 (read-only; addresses and
//! words only): the guest's game holds the host's boss sign (placed by the game's own sync), but its per-frame sign
//! rule refuses it: the sign context `0x1406F3440` -> `0x1406F3D70` marks a Client's co-op slots closed, and the rule
//! for an NPC sign needs one open slot. The context's byte +0x69 (a debug byte, 0 in the image) forces "shown" at the
//! rule's common end `0x1406F3CE1`. The host decides: it sends what its own game shows per NPC entity, and the guest
//! sets +0x69 only for a sign the host shows (fresh within [`FRESH`]). A guest's touch of a gold sign becomes a request
//! the host's game summons through its own `0x1406F8DB0`; field signs the host's scripts place are mirrored.
//!
//! Kept here so the rules are tested on the host; the cdylib only reads, calls and writes.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Progress kinds (`flag_sync`'s dispatch table; build 23 logs an unknown kind once per message and ignores it).
/// The host's verdicts (`id` = entries in the list, `who` = [`encode_shown`]); a guest's ask for them (`id` 0, `who`
/// [`ASK`]).
pub const KIND_SIGN_SHOWN: u8 = 57;
/// A guest's touch of a gold sign (`id` = the NPC entity, `who` = [`encode_request`]).
pub const KIND_SIGN_SUMMON: u8 = 58;
/// The host's answer to a touch (`id` = the NPC entity, `who` = [`encode_result`]).
pub const KIND_SIGN_RESULT: u8 = 59;
/// A sign the host's scripts placed (`id` = the NPC entity, `who` = [`Placed::encode`]).
pub const KIND_SIGN_PLACED: u8 = 60;
/// A sign the host's scripts deleted (`id` = the NPC entity, `who` = the reason word).
pub const KIND_SIGN_GONE: u8 = 61;
/// docs/plans/2026-12-09/07 (live switch `npc_sign_anywhere`, PORT item 164) decision 3: the host's availability of
/// its NPC signs for a guest (`id` = entries, `who` = [`encode_shown`] with the bool = [`available`]); sent instead of
/// [`KIND_SIGN_SHOWN`] while the host's switch is on.
pub const KIND_SIGN_AVAILABLE: u8 = 73;
/// Same spec, decision 4: a guest's own verdict of a sign event's area test (`id` = the area entity the test measures
/// from, `who` = [`region_word`]).
pub const KIND_REGION_IN: u8 = 74;
/// The common event that places the boss and story NPC signs (PlaceNPCSummonSign 2003[25] at its instruction [11]).
/// Research R1 (both games' build 25 instruction dumps): its main condition is group 1 = 3[0] (a flag), 3[26] (own
/// world), 4[7] (the NPC's character backread active) and 3[3] (entity 10000 within 10 m of the event's area entity).
pub const SIGN_EVENT: u32 = 90005780;
/// A guest's area word older than this no longer counts on the host (the guest resends while inside every
/// [`REGION_KEEPALIVE`]).
pub const REGION_FRESH: Duration = Duration::from_secs(2);
pub const REGION_KEEPALIVE: Duration = Duration::from_secs(1);
/// Area words the host keeps (an older entry is dropped first).
pub const REGION_MAX: usize = 16;

/// The `who` of a guest's ask for the host's whole list.
pub const ASK: &str = "?";
/// A host verdict older than this is "no" on the guest (the host resends its shown signs every [`KEEPALIVE`]).
pub const FRESH: Duration = Duration::from_secs(2);
/// The host resends every shown sign this often (so a still sign stays fresh on the guest).
pub const KEEPALIVE: Duration = Duration::from_secs(1);
/// The host reads its sign map this often.
pub const HOST_EVERY: Duration = Duration::from_millis(250);
/// A guest's request with no answer this long is over ("the host did not answer").
pub const ANSWER_WAIT: Duration = Duration::from_secs(3);
/// A guest asks for the host's list at most this often.
pub const ASK_EVERY: Duration = Duration::from_secs(5);
/// A guest asks again this often while it stays in the session (so the host knows a build 24 guest is still there).
pub const ASK_REFRESH: Duration = Duration::from_secs(30);
/// The host sends nothing more once no ask came for this long (a build 24 guest left; a build 23 guest never asks).
pub const ASK_EXPIRE: Duration = Duration::from_secs(75);
/// How long a summon answer or a script delete the guest heard names the reason a sign went from its map.
pub const GONE_WINDOW: Duration = Duration::from_secs(30);
/// Entries in one verdict message (the `who` text is at most 256 bytes; an entry is at most 24).
pub const LIST_CHUNK: usize = 8;
/// Verdicts the guest keeps (an older entry is dropped first).
pub const SHOWN_MAX: usize = 128;
/// Field signs a guest keeps waiting for a mirror.
pub const PLACED_MAX: usize = 64;

/// The lobby word of a session guest (CSSessionManager's lobby state 6, "Client").
pub const LOBBY_CLIENT: u32 = 6;
/// The summon's return address in the touch handler `0x1405B1BB0` (rva).
pub const TOUCH_RET: usize = 0x5B_20C1;
/// The sign context's return addresses (rva): the per-frame update `0x140700490` and the touch search `0x1406FB260`.
pub const CONTEXT_RET_UPDATE: usize = 0x70_051E;
pub const CONTEXT_RET_TOUCH_SEARCH: usize = 0x6F_B36F;

/// Which caller built a sign context.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Site {
    /// The per-frame update (its verdict is the sign's shown byte +0x30).
    Update,
    /// The touch search (a hidden sign cannot be touched).
    TouchSearch,
}

impl Site {
    pub fn text(self) -> &'static str {
        match self {
            Site::Update => "update",
            Site::TouchSearch => "touch search",
        }
    }
}

/// The caller of the sign context by its return address (pure); any other caller is left alone.
pub fn context_site(ret_rva: usize) -> Option<Site> {
    match ret_rva {
        CONTEXT_RET_UPDATE => Some(Site::Update),
        CONTEXT_RET_TOUCH_SEARCH => Some(Site::TouchSearch),
        _ => None,
    }
}

/// Whether a host verdict says "shown" and is fresh (pure).
pub fn fresh_and_shown(host_shown: Option<(bool, Duration)>) -> bool {
    matches!(host_shown, Some((true, age)) if age <= FRESH)
}

/// Whether the guest forces this sign's context to "shown" (+0x69 = 1) (pure): a session guest (lobby word 6, not in
/// a ceremony), the switch on, one of the two charted callers, an NPC sign, and the host showing that NPC's sign now.
pub fn force_shown(
    guest: bool,
    switch: bool,
    ret_site_ok: bool,
    npc: bool,
    lobby: u32,
    ceremony: bool,
    host_shown: Option<(bool, Duration)>,
) -> bool {
    guest && switch && ret_site_ok && npc && lobby == LOBBY_CLIENT && !ceremony && fresh_and_shown(host_shown)
}

/// The host's answer to a guest's touch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Summon {
    Summoned,
    PartyFull,
    AlreadyAsked,
    NoSign,
    Busy,
}

impl Summon {
    const ALL: [Summon; 5] = [Summon::Summoned, Summon::PartyFull, Summon::AlreadyAsked, Summon::NoSign, Summon::Busy];

    pub fn code(self) -> u8 {
        match self {
            Summon::Summoned => 1,
            Summon::PartyFull => 2,
            Summon::AlreadyAsked => 3,
            Summon::NoSign => 4,
            Summon::Busy => 5,
        }
    }

    pub fn from_code(code: u8) -> Option<Summon> {
        Summon::ALL.into_iter().find(|s| s.code() == code)
    }

    /// The word in the log lines.
    pub fn text(self) -> &'static str {
        match self {
            Summon::Summoned => "summoned",
            Summon::PartyFull => "party full",
            Summon::AlreadyAsked => "already asked",
            Summon::NoSign => "no sign",
            Summon::Busy => "busy",
        }
    }

    /// What the guest is told (spec 2026-12-09/07 decision 1, owner decision 7): nothing of ours for a summon (the
    /// game's own "summoned as a cooperator" row shows), failure texts without "host".
    pub fn message(self) -> Option<&'static str> {
        match self {
            Summon::Summoned => None,
            Summon::PartyFull => Some("The party is full"),
            Summon::AlreadyAsked => Some("This summon is already answering"),
            Summon::NoSign => Some("The sign is gone"),
            Summon::Busy => Some("Cannot summon right now"),
        }
    }
}

/// What the guest is told when no answer came in [`ANSWER_WAIT`] (no "Summoning..." of ours while the request
/// travels: the game's own 4058 text shows).
pub const MSG_NO_ANSWER: &str = "The summon got no answer";

/// The host's answer before it calls the game's summon (pure; the game's own order: party first, then the asked list).
/// `ready`: alive, loaded, no cutscene; `sign`: its own sign for that NPC is in its map; `shown`: its own game shows
/// that sign now (its update's +0x30: a sign its own player could not touch is not summoned for a guest either);
/// `npc_found`: the game's own character lookup the summon dereferences finds the NPC (the summon does not test it). A
/// read that failed is busy. For an NPC sign the summon `0x1406F8DB0` has no other refusal after its party and asked
/// tests (static, PORT item 135), so "summoned" here is what the game's call then does.
///
/// Spec 2026-12-09/07 decision 2 (`need_shown` false while `npc_sign_anywhere` is on): the host's own shown term is
/// dropped for a guest's request (research R2: the summon reads no player position or range; its NPC path reads the
/// party count, the session limit, the asked list and the NPC's lookup only).
#[allow(clippy::too_many_arguments)]
pub fn host_answer(
    ready: bool,
    sign: bool,
    shown: bool,
    need_shown: bool,
    npc_found: bool,
    party: Option<u32>,
    limit: Option<u32>,
    asked: Option<bool>,
) -> Summon {
    if !ready {
        return Summon::Busy;
    }
    if !sign {
        return Summon::NoSign;
    }
    if (need_shown && !shown) || !npc_found {
        return Summon::Busy;
    }
    match (party, limit) {
        (Some(p), Some(l)) if p as i32 >= l as i32 => Summon::PartyFull,
        (Some(_), Some(_)) => match asked {
            Some(true) => Summon::AlreadyAsked,
            Some(false) => Summon::Summoned,
            None => Summon::Busy,
        },
        _ => Summon::Busy,
    }
}

/// Spec 2026-12-09/07 decision 3: whether the host tells a guest its NPC sign is available (pure): the sign is in the
/// host's map, the party has room (the session limit read) and the sign was not asked yet; any read that failed is no.
pub fn available(sign: bool, party: Option<u32>, limit: Option<u32>, asked: Option<bool>) -> bool {
    sign && matches!((party, limit), (Some(p), Some(l)) if (p as i32) < (l as i32)) && asked == Some(false)
}

/// A guest's area word (pure): `1:block` while its own test is true, `0:block` when it turned false.
pub fn region_word(inside: bool, block: u32) -> String {
    format!("{}:{block}", u8::from(inside))
}

/// [`region_word`] read back: (inside, the guest's block); None for anything malformed.
pub fn parse_region_word(s: &str) -> Option<(bool, u32)> {
    let (i, b) = s.split_once(':')?;
    let inside = match i {
        "1" => true,
        "0" => false,
        _ => return None,
    };
    Some((inside, b.parse().ok()?))
}

/// What a guest sends for its own area test this time (pure): an edge always (true or false), and a true verdict
/// again once [`REGION_KEEPALIVE`] passed since the last word; None: nothing.
pub fn region_send(last: Option<(bool, Duration)>, inside: bool) -> Option<bool> {
    match last {
        None => inside.then_some(true),
        Some((was, _)) if was != inside => Some(inside),
        Some((true, age)) if inside && age >= REGION_KEEPALIVE => Some(true),
        _ => None,
    }
}

/// The host's kept area words: (area entity, sender) -> (inside, the sender's block, when).
#[derive(Clone, Debug, Default)]
pub struct RegionWords {
    words: Vec<(u32, u64, bool, u32, Instant)>,
}

impl RegionWords {
    pub fn note(&mut self, area: u32, from: u64, inside: bool, block: u32, now: Instant) {
        self.words.retain(|w| !(w.0 == area && w.1 == from));
        if self.words.len() >= REGION_MAX {
            self.words.remove(0);
        }
        self.words.push((area, from, inside, block, now));
    }

    /// A guest inside `area` by a fresh word: (sender, its block, the word's age); None: nobody.
    pub fn inside(&self, area: u32, now: Instant) -> Option<(u64, u32, Duration)> {
        self.words.iter().filter(|w| w.0 == area && w.2).map(|w| (w.1, w.3, now.saturating_duration_since(w.4))).find(|w| w.2 <= REGION_FRESH)
    }

    pub fn clear(&mut self) {
        self.words.clear();
    }
}

/// Whether the host's own area test of the sign event is answered true for a guest (pure): the host's own test was
/// false (a true one is the game's own), the switch on, this game the session host, the event the sign event, and a
/// guest inside that area by a fresh word.
pub fn region_yes(vanilla: bool, switch: bool, host: bool, event: u32, guest_inside: bool) -> bool {
    !vanilla && switch && host && event == SIGN_EVENT && guest_inside
}

/// Whether the guest's touch of a sign is sent to the host instead of running its own summon (pure): a session guest,
/// the switch on, an NPC sign, and the touch handler's call (`TOUCH_RET`).
pub fn forward_touch(guest: bool, in_session: bool, switch: bool, npc: bool, ret_rva: usize) -> bool {
    guest && in_session && switch && npc && ret_rva == TOUCH_RET
}

/// Whether the guest adds its own copy of a field sign the host placed (pure): the sign's block is loaded here, the
/// NPC is found here, and this game has no sign for it yet (the game's add refuses a duplicate too).
pub fn may_add_copy(block_loaded: bool, npc_found: bool, exists: bool) -> bool {
    block_loaded && npc_found && !exists
}

/// Why a copy is not added (pure), or None when it may be.
pub fn add_refusal(block_loaded: bool, npc_found: bool, exists: bool) -> Option<&'static str> {
    if exists {
        Some("this game has the sign")
    } else if !block_loaded {
        Some("block not loaded")
    } else if !npc_found {
        Some("NPC not found")
    } else {
        None
    }
}

/// A verdict list `entity:block:shown,...` (pure).
pub fn encode_shown(list: &[(u32, u32, bool)]) -> String {
    list.iter().map(|(e, b, s)| format!("{e}:{b}:{}", u8::from(*s))).collect::<Vec<_>>().join(",")
}

/// [`encode_shown`] read back (pure); None for anything malformed (an empty text is an empty list).
pub fn decode_shown(s: &str) -> Option<Vec<(u32, u32, bool)>> {
    if s.is_empty() {
        return Some(Vec::new());
    }
    s.split(',')
        .map(|item| {
            let mut p = item.split(':');
            let e = p.next()?.parse::<u32>().ok()?;
            let b = p.next()?.parse::<u32>().ok()?;
            let shown = match p.next()? {
                "1" => true,
                "0" => false,
                _ => return None,
            };
            p.next().is_none().then_some((e, b, shown))
        })
        .collect()
}

/// A list cut into messages of at most [`LIST_CHUNK`] entries: (entries, text) each (pure).
pub fn shown_messages(list: &[(u32, u32, bool)]) -> Vec<(u32, String)> {
    list.chunks(LIST_CHUNK).map(|c| (c.len() as u32, encode_shown(c))).collect()
}

/// A guest's request: `block:nonce` (pure).
pub fn encode_request(block: u32, nonce: u32) -> String {
    format!("{block}:{nonce}")
}

pub fn decode_request(s: &str) -> Option<(u32, u32)> {
    let (b, n) = s.split_once(':')?;
    Some((b.parse().ok()?, n.parse().ok()?))
}

/// The host's answer: `code:nonce:party:limit` (a party or limit not read is `-`) (pure).
pub fn encode_result(r: Summon, nonce: u32, party: Option<u32>, limit: Option<u32>) -> String {
    let opt = |v: Option<u32>| v.map_or_else(|| "-".to_string(), |v| v.to_string());
    format!("{}:{nonce}:{}:{}", r.code(), opt(party), opt(limit))
}

pub fn decode_result(s: &str) -> Option<(Summon, u32, Option<u32>, Option<u32>)> {
    let mut p = s.split(':');
    let r = Summon::from_code(p.next()?.parse().ok()?)?;
    let nonce = p.next()?.parse().ok()?;
    let opt = |t: &str| if t == "-" { Some(None) } else { t.parse::<u32>().ok().map(Some) };
    let party = opt(p.next()?)?;
    let limit = opt(p.next()?)?;
    p.next().is_none().then_some((r, nonce, party, limit))
}

/// The add's arguments a field sign needs on the guest (the NPC entity travels as the message's id).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    pub sign_type: u8,
    pub region: u32,
    pub summon_flag: u32,
    pub block: u32,
    pub dismiss_flag: u32,
    pub byte: u8,
}

impl Placed {
    /// `type:region:summon flag:block:dismiss flag:byte` (pure).
    pub fn encode(&self) -> String {
        format!("{}:{}:{}:{}:{}:{}", self.sign_type, self.region, self.summon_flag, self.block, self.dismiss_flag, self.byte)
    }

    pub fn decode(s: &str) -> Option<Placed> {
        let v: Vec<&str> = s.split(':').collect();
        if v.len() != 6 {
            return None;
        }
        Some(Placed {
            sign_type: v[0].parse().ok()?,
            region: v[1].parse().ok()?,
            summon_flag: v[2].parse().ok()?,
            block: v[3].parse().ok()?,
            dismiss_flag: v[4].parse().ok()?,
            byte: v[5].parse().ok()?,
        })
    }
}

/// The host's verdicts as the guest holds them: NPC entity -> (shown, when received).
#[derive(Default)]
pub struct HostShown {
    map: HashMap<u32, (bool, Instant)>,
}

impl HostShown {
    /// One verdict received at `now`; a full table drops its oldest entry first.
    pub fn note(&mut self, entity: u32, shown: bool, now: Instant) {
        if !self.map.contains_key(&entity)
            && self.map.len() >= SHOWN_MAX
            && let Some(oldest) = self.map.iter().min_by_key(|(_, (_, t))| *t).map(|(e, _)| *e)
        {
            self.map.remove(&oldest);
        }
        self.map.insert(entity, (shown, now));
    }

    /// The host's verdict on `entity` and its age, if one came.
    pub fn get(&self, entity: u32, now: Instant) -> Option<(bool, Duration)> {
        self.map.get(&entity).map(|(s, t)| (*s, now.saturating_duration_since(*t)))
    }

    /// Whether any verdict is shown and fresh (the guest's hook has work).
    pub fn any_fresh(&self, now: Instant) -> bool {
        self.map.values().any(|(s, t)| *s && now.saturating_duration_since(*t) <= FRESH)
    }

    /// Whether no verdict ever came (the guest's map walk then has nothing to watch).
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn clear(&mut self) {
        self.map.clear();
    }
}

/// Whether the guest asks for the host's list now (pure): never asked; a new load and [`ASK_EVERY`] since the last
/// ask; or [`ASK_REFRESH`] since the last ask (the host's [`ASK_EXPIRE`] then never runs out while the guest stays).
pub fn ask_due(since_last: Option<Duration>, new_load: bool) -> bool {
    match since_last {
        None => true,
        Some(d) => (new_load && d >= ASK_EVERY) || d >= ASK_REFRESH,
    }
}

/// The host's side of the verdicts: what was sent, when the shown ones were last resent, when a guest last asked.
#[derive(Default)]
pub struct Publisher {
    last: HashMap<u32, (u32, bool)>,
    kept_at: Option<Instant>,
    /// The last ask of a build 24 guest (a build 23 guest never asks, so a host with no ask in [`ASK_EXPIRE`] sends
    /// nothing).
    asked_at: Option<Instant>,
}

impl Publisher {
    /// A guest asked at `now`.
    pub fn ask(&mut self, now: Instant) {
        self.asked_at = Some(now);
    }

    /// Whether a guest asked within [`ASK_EXPIRE`] (pure): the host sends only then.
    pub fn asked(&self, now: Instant) -> bool {
        self.asked_at.is_some_and(|t| now.saturating_duration_since(t) <= ASK_EXPIRE)
    }

    /// The changes since the last read: new or changed entries, and the entries no longer in the map as not shown
    /// (pure; remembers `now` as the last read).
    pub fn changes(&mut self, current: &[(u32, u32, bool)]) -> Vec<(u32, u32, bool)> {
        let mut out: Vec<(u32, u32, bool)> = current
            .iter()
            .filter(|(e, b, s)| self.last.get(e) != Some(&(*b, *s)))
            .copied()
            .collect();
        for (e, (b, s)) in &self.last {
            if *s && !current.iter().any(|(c, _, _)| c == e) {
                out.push((*e, *b, false));
            }
        }
        self.last = current.iter().map(|(e, b, s)| (*e, (*b, *s))).collect();
        out
    }

    /// What to send now (pure): nothing before a guest asked; the whole list when `full` (an ask, a load); else the
    /// changes, and every shown entry when the keepalive is due.
    pub fn to_send(&mut self, current: &[(u32, u32, bool)], changes: &[(u32, u32, bool)], full: bool, now: Instant) -> Vec<(u32, u32, bool)> {
        if !self.asked(now) {
            return Vec::new();
        }
        let keep = self.kept_at.is_none_or(|t| now.saturating_duration_since(t) >= KEEPALIVE);
        let mut out: Vec<(u32, u32, bool)> = if full {
            current.to_vec()
        } else if keep {
            current.iter().filter(|(_, _, s)| *s).copied().collect()
        } else {
            Vec::new()
        };
        if full || keep {
            self.kept_at = Some(now);
        }
        for c in changes {
            if !out.iter().any(|(e, _, _)| *e == c.0) {
                out.push(*c);
            }
        }
        out
    }

    /// A session ended: nothing was sent and nobody asked.
    pub fn reset(&mut self) {
        *self = Publisher::default();
    }
}

/// A guest's request in flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Asking {
    pub entity: u32,
    pub nonce: u32,
    pub at: Instant,
}

impl Asking {
    /// Whether the answer is overdue (pure).
    pub fn overdue(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.at) > ANSWER_WAIT
    }

    /// Whether an answer belongs to this request (pure).
    pub fn answered_by(&self, entity: u32, nonce: u32) -> bool {
        self.entity == entity && self.nonce == nonce
    }
}

/// The guest's field-sign mirror: the host's placements waiting for a copy, and the copies this game added (with the
/// load they were added in).
#[derive(Default)]
pub struct Mirror {
    pub pending: HashMap<u32, Placed>,
    pub added: HashMap<u32, u32>,
    /// The load in which a placement was last tried (a refusal by the game is not tried again in that load).
    tried: HashMap<u32, u32>,
    /// The last refusal logged per placement (its line is written once per reason, not once per load).
    refused: HashMap<u32, &'static str>,
}

impl Mirror {
    /// The host placed a sign (a newer placement replaces an older one; a full table takes nothing new).
    pub fn placed(&mut self, entity: u32, p: Placed) {
        if self.pending.len() >= PLACED_MAX && !self.pending.contains_key(&entity) {
            return;
        }
        self.pending.insert(entity, p);
    }

    /// The host's script deleted the sign: whether this game added a copy (to delete it); the entry is forgotten.
    pub fn gone(&mut self, entity: u32) -> bool {
        self.pending.remove(&entity);
        self.tried.remove(&entity);
        self.refused.remove(&entity);
        self.added.remove(&entity).is_some()
    }

    /// Whether a refusal of `entity`'s placement for `why` is new (pure): the line is written once per placement and
    /// reason, so a sign that waits across many loads (a boss sign this game already holds, a block far away) spends
    /// one line, not one a load.
    pub fn first_refusal(&mut self, entity: u32, why: &'static str) -> bool {
        self.refused.insert(entity, why) != Some(why)
    }

    /// Whether `entity`'s placement may be tried in `load` (pure): pending, no copy of this load, not tried and refused
    /// by the game in this load.
    pub fn may_try(&self, entity: u32, load: u32) -> bool {
        self.pending.contains_key(&entity) && self.added.get(&entity) != Some(&load) && self.tried.get(&entity) != Some(&load)
    }

    /// The game's add was called in `load`; `exists` after it.
    pub fn tried(&mut self, entity: u32, load: u32, exists: bool) {
        self.tried.insert(entity, load);
        if exists {
            self.added.insert(entity, load);
        }
    }

    /// A copy this game added is no longer in its map: why (pure: a load in between is a reset, else the game removed
    /// it, a summon or a script), and it is forgotten (a later load may add it again).
    pub fn copy_lost(&mut self, entity: u32, load: u32) -> Option<&'static str> {
        let at = self.added.remove(&entity)?;
        Some(if at != load { "reset" } else { "removed by the game (party or script)" })
    }

    pub fn clear(&mut self) {
        *self = Mirror::default();
    }
}

/// Why a sign the guest watched left its map (pure): a load in between is a reset; else a script delete the host
/// reported, a summon answer the guest heard (its own request or the host's own touch) for that NPC, the host's verdict
/// now "hidden", the host still showing it, or nothing known.
pub fn gone_reason(seen_load: u32, load: u32, script: bool, summoned: bool, host: Option<(bool, Duration)>) -> &'static str {
    if seen_load != load {
        "reset"
    } else if script {
        "script delete"
    } else if summoned {
        "party"
    } else {
        match host {
            Some((false, _)) => "the host hides it too",
            Some((true, age)) if age <= FRESH => "the host still shows it",
            _ => "unknown",
        }
    }
}

/// The NPC signs in the guest's own map that it watches (the ones a host verdict names, its synced boss signs
/// included, and the copies it added), so their end is logged whoever removed them; with the summon answers and script
/// deletes heard, which name the reason ([`gone_reason`]).
#[derive(Default)]
pub struct Watched {
    seen: HashMap<u32, u32>,
    summoned: HashMap<u32, Instant>,
    scripted: HashMap<u32, Instant>,
}

impl Watched {
    /// `entity`'s sign is in the map in `load` (a full table forgets everything first: it only names reasons).
    pub fn seen(&mut self, entity: u32, load: u32) {
        if self.seen.len() >= SHOWN_MAX && !self.seen.contains_key(&entity) {
            self.seen.clear();
        }
        self.seen.insert(entity, load);
    }

    /// `entity`'s sign was seen in `load` unless a later sighting is already kept (a copy added in that load).
    pub fn seen_since(&mut self, entity: u32, load: u32) {
        if !self.seen.contains_key(&entity) {
            self.seen(entity, load);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }

    /// `entity`'s sign is no longer watched (this game deletes its own copy and logs that itself).
    pub fn forget(&mut self, entity: u32) {
        self.seen.remove(&entity);
    }

    /// A summon from `entity`'s sign was answered "summoned" (any guest's request, or the host's own touch).
    pub fn summoned(&mut self, entity: u32, now: Instant) {
        Self::note(&mut self.summoned, entity, now);
    }

    /// The host's script deleted `entity`'s sign.
    pub fn script_gone(&mut self, entity: u32, now: Instant) {
        Self::note(&mut self.scripted, entity, now);
    }

    fn note(map: &mut HashMap<u32, Instant>, entity: u32, now: Instant) {
        if map.len() >= SHOWN_MAX && !map.contains_key(&entity) {
            map.retain(|_, t| now.saturating_duration_since(*t) <= GONE_WINDOW);
            if map.len() >= SHOWN_MAX {
                map.clear();
            }
        }
        map.insert(entity, now);
    }

    /// The watched signs no longer in `present` (pure apart from `host`), each with its reason; they are forgotten.
    pub fn lost(
        &mut self,
        present: &[u32],
        load: u32,
        now: Instant,
        host: impl Fn(u32) -> Option<(bool, Duration)>,
    ) -> Vec<(u32, &'static str)> {
        let recent = |map: &HashMap<u32, Instant>, e: u32| map.get(&e).is_some_and(|t| now.saturating_duration_since(*t) <= GONE_WINDOW);
        let mut out: Vec<(u32, &'static str)> = self
            .seen
            .iter()
            .filter(|(e, _)| !present.contains(e))
            .map(|(e, seen_load)| (*e, gone_reason(*seen_load, load, recent(&self.scripted, *e), recent(&self.summoned, *e), host(*e))))
            .collect();
        out.sort_unstable();
        for (e, _) in &out {
            self.seen.remove(e);
        }
        out
    }
}

/// When the guest's sign_view line is written: once per (NPC, site, load) and when its verdict changes.
#[derive(Default)]
pub struct ViewLog {
    seen: HashMap<(u32, Site), (u32, bool, Option<bool>)>,
}

impl ViewLog {
    /// Whether this view is new or changed (pure; remembers it). `host`: the host's verdict as fresh-and-shown, or None
    /// when no verdict came.
    pub fn changed(&mut self, entity: u32, site: Site, load: u32, forced: bool, host: Option<bool>) -> bool {
        if self.seen.len() >= SHOWN_MAX && !self.seen.contains_key(&(entity, site)) {
            self.seen.clear();
        }
        self.seen.insert((entity, site), (load, forced, host)) != Some((load, forced, host))
    }
}

/// The host's sign_view line on a change (pure).
pub fn host_line(entity: u32, shown: bool, party: Option<u32>, limit: Option<u32>) -> String {
    let opt = |v: Option<u32>| v.map_or_else(|| "?".to_string(), |v| v.to_string());
    format!("sign_view: host shows NPC {entity} {} (party {}/{})", if shown { "y" } else { "n" }, opt(party), opt(limit))
}

/// The host's verdict for the guest's line: `y`, `n` (shown no, or stale) or `?` (none came), and its age (pure).
pub fn host_text(host_shown: Option<(bool, Duration)>) -> (&'static str, String) {
    match host_shown {
        Some((s, age)) => (if s && age <= FRESH { "y" } else { "n" }, age.as_millis().to_string()),
        None => ("?", "-".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRESH_SHOWN: Option<(bool, Duration)> = Some((true, Duration::from_millis(300)));

    #[test]
    fn caller_and_return_filter() {
        assert_eq!(context_site(0x70_051E), Some(Site::Update));
        assert_eq!(context_site(0x6F_B36F), Some(Site::TouchSearch));
        // The update's second context call (a player-sign count) and every other caller: left alone.
        assert_eq!(context_site(0x70_0949), None);
        assert_eq!(context_site(0x6F_D6D7), None);
        assert_eq!(context_site(0), None);
        assert!(force_shown(true, true, true, true, LOBBY_CLIENT, false, FRESH_SHOWN));
        assert!(!force_shown(true, true, false, true, LOBBY_CLIENT, false, FRESH_SHOWN), "another caller");
        // Not a session guest: lobby word 3 (host), 0 (alone), a ceremony, or the role says no.
        assert!(!force_shown(true, true, true, true, 3, false, FRESH_SHOWN));
        assert!(!force_shown(true, true, true, true, 0, false, FRESH_SHOWN));
        assert!(!force_shown(true, true, true, true, LOBBY_CLIENT, true, FRESH_SHOWN));
        assert!(!force_shown(false, true, true, true, LOBBY_CLIENT, false, FRESH_SHOWN));
        // The switch off: the guest's game decides alone (build 23).
        assert!(!force_shown(true, false, true, true, LOBBY_CLIENT, false, FRESH_SHOWN));
    }

    #[test]
    fn npc_only() {
        assert!(!force_shown(true, true, true, false, LOBBY_CLIENT, false, FRESH_SHOWN));
        assert!(!forward_touch(true, true, true, false, TOUCH_RET));
        assert!(forward_touch(true, true, true, true, TOUCH_RET));
    }

    #[test]
    fn force_only_when_the_host_entry_is_fresh_and_shown() {
        let f = |h| force_shown(true, true, true, true, LOBBY_CLIENT, false, h);
        assert!(f(Some((true, Duration::ZERO))));
        assert!(f(Some((true, FRESH))));
        assert!(!f(Some((true, FRESH + Duration::from_millis(1)))), "stale");
        assert!(!f(Some((false, Duration::ZERO))), "the host hides it");
        assert!(!f(None), "no verdict came (an older host, a load)");
        // The table: a note is read back with its age; the newest note wins.
        let t0 = Instant::now();
        let mut h = HostShown::default();
        h.note(10000716, true, t0);
        assert_eq!(h.get(10000716, t0 + Duration::from_millis(500)), Some((true, Duration::from_millis(500))));
        assert!(h.any_fresh(t0 + Duration::from_millis(500)));
        assert!(!h.any_fresh(t0 + Duration::from_secs(3)));
        h.note(10000716, false, t0 + Duration::from_secs(1));
        assert_eq!(h.get(10000716, t0 + Duration::from_secs(1)), Some((false, Duration::ZERO)));
        assert_eq!(h.get(1, t0), None);
        // A full table drops the oldest entry.
        let mut full = HostShown::default();
        for e in 0..SHOWN_MAX as u32 {
            full.note(e, true, t0 + Duration::from_millis(u64::from(e)));
        }
        full.note(9_999_999, true, t0 + Duration::from_secs(9));
        assert_eq!(full.get(0, t0), None);
        assert!(full.get(1, t0 + Duration::from_secs(9)).is_some() && full.get(9_999_999, t0 + Duration::from_secs(9)).is_some());
        h.clear();
        assert_eq!(h.get(10000716, t0), None);
        assert_eq!(host_text(Some((true, Duration::from_millis(40)))), ("y", "40".to_string()));
        assert_eq!(host_text(Some((true, Duration::from_secs(3)))).0, "n");
        assert_eq!(host_text(None), ("?", "-".to_string()));
    }

    #[test]
    fn shown_list_round_trip() {
        let list = vec![(10000716, 0x0a00_0000, true), (1042360700, 0, false)];
        let text = encode_shown(&list);
        assert_eq!(text, "10000716:167772160:1,1042360700:0:0");
        assert_eq!(decode_shown(&text), Some(list.clone()));
        assert_eq!(decode_shown(""), Some(Vec::new()));
        assert_eq!(decode_shown(ASK), None, "an ask is not a list");
        assert_eq!(decode_shown("1:2:3"), None);
        assert_eq!(decode_shown("1:2"), None);
        assert_eq!(decode_shown("1:2:1:4"), None);
        assert_eq!(decode_shown("x:2:1"), None);
        // The longest entry fits LIST_CHUNK times in the message's 256 bytes.
        let long: Vec<(u32, u32, bool)> = (0..LIST_CHUNK).map(|_| (u32::MAX, u32::MAX, true)).collect();
        assert!(encode_shown(&long).len() <= 256);
        let many: Vec<(u32, u32, bool)> = (0..19).map(|e| (e, 0, true)).collect();
        let msgs = shown_messages(&many);
        assert_eq!(msgs.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [8, 8, 3]);
        let back: Vec<(u32, u32, bool)> = msgs.iter().flat_map(|(_, t)| decode_shown(t).unwrap()).collect();
        assert_eq!(back, many);
        // The request, the answer and a placement round-trip; junk does not decode.
        assert_eq!(decode_request(&encode_request(0x0a00_0000, 77)), Some((0x0a00_0000, 77)));
        assert_eq!(decode_request("1"), None);
        for r in Summon::ALL {
            assert_eq!(decode_result(&encode_result(r, 5, Some(2), Some(6))), Some((r, 5, Some(2), Some(6))));
            assert_eq!(Summon::from_code(r.code()), Some(r));
        }
        assert_eq!(decode_result(&encode_result(Summon::Busy, 1, None, None)), Some((Summon::Busy, 1, None, None)));
        assert_eq!(decode_result("9:1:-:-"), None);
        assert_eq!(decode_result("1:1:2"), None);
        let p = Placed { sign_type: 20, region: 10002722, summon_flag: 10002164, block: 0x0a00_0000, dismiss_flag: 10002165, byte: 1 };
        assert_eq!(p.encode(), "20:10002722:10002164:167772160:10002165:1");
        assert_eq!(Placed::decode(&p.encode()), Some(p));
        assert_eq!(Placed::decode("20:1:2:3:4"), None);
        assert_eq!(Placed::decode("300:1:2:3:4:5"), None);
    }

    #[test]
    fn touch_never_forwarded_when_off_or_not_a_guest() {
        assert!(forward_touch(true, true, true, true, TOUCH_RET));
        assert!(!forward_touch(true, true, false, true, TOUCH_RET), "switch off");
        assert!(!forward_touch(false, true, true, true, TOUCH_RET), "the host's own touch");
        assert!(!forward_touch(true, false, true, true, TOUCH_RET), "no session");
        assert!(!forward_touch(true, true, true, true, 0x6F_EF5E), "the add-time path");
        assert!(!forward_touch(true, true, true, true, 0x12_3456), "the host task's own call");
        // The host's answer, in the game's own order.
        assert_eq!(host_answer(true, true, true, true, true, Some(2), Some(6), Some(false)), Summon::Summoned);
        assert_eq!(host_answer(true, true, true, true, true, Some(6), Some(6), Some(false)), Summon::PartyFull);
        assert_eq!(host_answer(true, true, true, true, true, Some(1), Some(6), Some(true)), Summon::AlreadyAsked);
        assert_eq!(host_answer(true, false, true, true, true, Some(1), Some(6), Some(false)), Summon::NoSign);
        assert_eq!(host_answer(false, true, true, true, true, Some(1), Some(6), Some(false)), Summon::Busy, "dead, loading or a cutscene");
        assert_eq!(host_answer(true, true, true, true, false, Some(1), Some(6), Some(false)), Summon::Busy, "the NPC is not loaded");
        assert_eq!(host_answer(true, true, true, true, true, None, Some(6), Some(false)), Summon::Busy);
        assert_eq!(host_answer(true, true, true, true, true, Some(1), Some(6), None), Summon::Busy);
        // A request is overdue after ANSWER_WAIT and answered only by its own entity and nonce.
        let t0 = Instant::now();
        let a = Asking { entity: 7, nonce: 3, at: t0 };
        assert!(!a.overdue(t0 + ANSWER_WAIT));
        assert!(a.overdue(t0 + ANSWER_WAIT + Duration::from_millis(1)));
        assert!(a.answered_by(7, 3) && !a.answered_by(7, 4) && !a.answered_by(8, 3));
    }

    #[test]
    fn duplicate_add_refused() {
        assert!(may_add_copy(true, true, false));
        assert!(!may_add_copy(true, true, true));
        assert!(!may_add_copy(false, true, false));
        assert!(!may_add_copy(true, false, false));
        assert_eq!(add_refusal(true, true, true), Some("this game has the sign"));
        assert_eq!(add_refusal(false, true, false), Some("block not loaded"));
        assert_eq!(add_refusal(true, false, false), Some("NPC not found"));
        assert_eq!(add_refusal(true, true, false), None);
        // The mirror: tried once per load; an added copy is not added again in its load; a script delete removes it.
        let p = Placed { sign_type: 20, region: 1, summon_flag: 2, block: 3, dismiss_flag: 4, byte: 0 };
        let mut m = Mirror::default();
        assert!(!m.may_try(9, 1));
        m.placed(9, p);
        assert!(m.may_try(9, 1));
        m.tried(9, 1, false);
        assert!(!m.may_try(9, 1), "refused by the game: not again this load");
        assert!(m.may_try(9, 2));
        m.tried(9, 2, true);
        assert!(!m.may_try(9, 2));
        assert_eq!(m.copy_lost(9, 2), Some("removed by the game (party or script)"));
        assert!(!m.may_try(9, 2), "lost in its load: not added again until a load");
        assert!(m.may_try(9, 3));
        m.tried(9, 3, true);
        assert_eq!(m.copy_lost(9, 4), Some("reset"));
        assert_eq!(m.copy_lost(9, 4), None);
        m.tried(9, 4, true);
        assert!(m.gone(9), "a copy this game added is deleted");
        assert!(!m.gone(9));
        assert!(!m.may_try(9, 5));
        m.placed(8, p);
        assert!(!m.gone(8), "never added: nothing to delete");
        for e in 0..PLACED_MAX as u32 {
            m.placed(100 + e, p);
        }
        m.placed(5, p);
        assert!(!m.pending.contains_key(&5));
        m.clear();
        assert!(m.pending.is_empty() && m.added.is_empty());
    }

    #[test]
    fn the_host_sends_only_after_an_ask() {
        let t0 = Instant::now();
        let mut p = Publisher::default();
        let cur = vec![(1, 0, true), (2, 0, false)];
        let ch = p.changes(&cur);
        assert_eq!(ch, cur);
        assert!(p.to_send(&cur, &ch, true, t0).is_empty(), "nobody asked: a build 23 guest gets nothing");
        p.ask(t0);
        assert_eq!(p.to_send(&cur, &[], true, t0), cur, "an ask or a load: the whole list");
        // Nothing changed, the keepalive not due: nothing; due: the shown ones.
        assert!(p.changes(&cur).is_empty());
        assert!(p.to_send(&cur, &[], false, t0 + Duration::from_millis(500)).is_empty());
        assert_eq!(p.to_send(&cur, &[], false, t0 + KEEPALIVE), vec![(1, 0, true)]);
        // A change goes at once, once; a sign gone from the map is sent as not shown.
        let cur2 = vec![(2, 0, true)];
        let ch2 = p.changes(&cur2);
        assert_eq!(ch2, vec![(2, 0, true), (1, 0, false)]);
        let sent = p.to_send(&cur2, &ch2, false, t0 + KEEPALIVE + Duration::from_millis(100));
        assert_eq!(sent, vec![(2, 0, true), (1, 0, false)]);
        p.reset();
        assert!(!p.asked(t0));
        // The host's line.
        assert_eq!(host_line(10000716, true, Some(2), Some(6)), "sign_view: host shows NPC 10000716 y (party 2/6)");
        assert_eq!(host_line(1, false, None, None), "sign_view: host shows NPC 1 n (party ?/?)");
    }

    #[test]
    fn the_view_line_is_written_once_per_load_and_on_change() {
        let mut v = ViewLog::default();
        assert!(v.changed(7, Site::Update, 1, false, None));
        assert!(!v.changed(7, Site::Update, 1, false, None));
        assert!(v.changed(7, Site::TouchSearch, 1, false, None), "each caller once");
        assert!(v.changed(7, Site::Update, 1, true, Some(true)), "forced now");
        assert!(!v.changed(7, Site::Update, 1, true, Some(true)));
        assert!(v.changed(7, Site::Update, 2, true, Some(true)), "a new load");
        assert_eq!(Site::Update.text(), "update");
        assert_eq!(Site::TouchSearch.text(), "touch search");
        // The kinds are the batch's 57-61, clear of build 23's (highest 47) and the combat plan's 48-50.
        let kinds = [KIND_SIGN_SHOWN, KIND_SIGN_SUMMON, KIND_SIGN_RESULT, KIND_SIGN_PLACED, KIND_SIGN_GONE];
        assert_eq!(kinds, [57, 58, 59, 60, 61]);
    }

    /// Review of build 24: the host summons for a guest only what its own game shows now (its own touch could not
    /// either).
    #[test]
    fn a_sign_the_host_hides_is_not_summoned() {
        assert_eq!(host_answer(true, true, false, true, true, Some(1), Some(6), Some(false)), Summon::Busy);
        assert_eq!(host_answer(true, false, false, true, true, Some(1), Some(6), Some(false)), Summon::NoSign, "no sign first");
        assert_eq!(host_answer(false, true, false, true, true, Some(1), Some(6), Some(false)), Summon::Busy);
    }

    /// docs/plans/2026-12-09/07 decision 1: no text of ours for a summon (the game's own row shows); the failure texts
    /// never name the host.
    #[test]
    fn summoned_shows_no_text() {
        assert_eq!(Summon::Summoned.message(), None);
        for s in [Summon::PartyFull, Summon::AlreadyAsked, Summon::NoSign, Summon::Busy] {
            let m = s.message().expect("a failure has a text");
            assert!(!m.to_lowercase().contains("host"), "{m}");
        }
        assert!(!MSG_NO_ANSWER.to_lowercase().contains("host"));
        assert_eq!(Summon::PartyFull.message(), Some("The party is full"));
        assert_eq!(Summon::NoSign.message(), Some("The sign is gone"));
        assert_eq!(Summon::Busy.message(), Some("Cannot summon right now"));
    }

    /// Same spec, decision 2: with `npc_sign_anywhere` on, a guest's request needs no shown sign on the host (the host
    /// may be far from it); everything else still decides, in the game's order.
    #[test]
    fn a_guest_request_needs_no_shown() {
        assert_eq!(host_answer(true, true, false, false, true, Some(2), Some(6), Some(false)), Summon::Summoned);
        assert_eq!(host_answer(true, true, false, true, true, Some(2), Some(6), Some(false)), Summon::Busy, "switch off: build 25");
        assert_eq!(host_answer(true, true, false, false, false, Some(2), Some(6), Some(false)), Summon::Busy, "the NPC still must be found");
        assert_eq!(host_answer(true, false, false, false, true, Some(2), Some(6), Some(false)), Summon::NoSign);
        assert_eq!(host_answer(false, true, false, false, true, Some(2), Some(6), Some(false)), Summon::Busy);
        assert_eq!(host_answer(true, true, false, false, true, Some(6), Some(6), Some(false)), Summon::PartyFull);
        assert_eq!(host_answer(true, true, false, false, true, Some(2), Some(6), Some(true)), Summon::AlreadyAsked);
    }

    /// Same spec, decision 3: available = in the map, room in the party, not asked; a failed read is no.
    #[test]
    fn available_needs_room_and_no_ask() {
        assert!(available(true, Some(2), Some(6), Some(false)));
        assert!(!available(false, Some(2), Some(6), Some(false)), "no sign");
        assert!(!available(true, Some(6), Some(6), Some(false)), "party full");
        assert!(!available(true, Some(2), Some(6), Some(true)), "already asked");
        assert!(!available(true, None, Some(6), Some(false)));
        assert!(!available(true, Some(2), None, Some(false)));
        assert!(!available(true, Some(2), Some(6), None));
    }

    /// Same spec, decision 4: the guest's area word (edges and a keepalive while inside) and the host's answer, only for
    /// the sign event, only for a fresh word.
    #[test]
    fn a_guest_inside_the_sign_area_counts_on_the_host() {
        assert_eq!(parse_region_word(&region_word(true, 0xa000000)), Some((true, 0xa000000)));
        assert_eq!(parse_region_word(&region_word(false, 7)), Some((false, 7)));
        assert_eq!(parse_region_word("2:7"), None);
        assert_eq!(parse_region_word("1"), None);
        let ms = Duration::from_millis;
        assert_eq!(region_send(None, true), Some(true));
        assert_eq!(region_send(None, false), None, "nothing to say before the first true");
        assert_eq!(region_send(Some((true, ms(10))), true), None);
        assert_eq!(region_send(Some((true, REGION_KEEPALIVE)), true), Some(true), "keepalive");
        assert_eq!(region_send(Some((true, ms(10))), false), Some(false), "edge out");
        assert_eq!(region_send(Some((false, ms(5000))), false), None);
        assert_eq!(region_send(Some((false, ms(10))), true), Some(true), "edge in");
        let t0 = Instant::now();
        let mut w = RegionWords::default();
        w.note(10002722, 5, true, 0xa000000, t0);
        assert_eq!(w.inside(10002722, t0 + ms(500)), Some((5, 0xa000000, ms(500))));
        assert_eq!(w.inside(10002722, t0 + REGION_FRESH + ms(1)), None, "stale");
        assert_eq!(w.inside(10002723, t0), None, "another area");
        w.note(10002722, 5, false, 0xa000000, t0);
        assert_eq!(w.inside(10002722, t0), None, "the guest left the area");
        for i in 0..(REGION_MAX as u32 + 2) {
            w.note(i, 9, true, 0, t0);
        }
        assert_eq!(w.inside(0, t0), None, "oldest dropped");
        assert!(w.inside(REGION_MAX as u32 + 1, t0).is_some());
        assert!(region_yes(false, true, true, SIGN_EVENT, true));
        assert!(!region_yes(true, true, true, SIGN_EVENT, true), "the host's own test was true: the game's own");
        assert!(!region_yes(false, false, true, SIGN_EVENT, true), "switch off");
        assert!(!region_yes(false, true, false, SIGN_EVENT, true), "not the host");
        assert!(!region_yes(false, true, true, 10002860, true), "another event (a boss start is spec 02's)");
        assert!(!region_yes(false, true, true, SIGN_EVENT, false), "no guest inside");
    }

    /// Review of build 24: a host stops sending once no build 24 guest asked for [`ASK_EXPIRE`]; a guest that stays
    /// asks again every [`ASK_REFRESH`], so its host never stops while it is there.
    #[test]
    fn the_ask_runs_out_unless_the_guest_asks_again() {
        assert!(ask_due(None, false), "never asked");
        assert!(!ask_due(Some(Duration::from_secs(1)), true), "a new load, but too soon");
        assert!(ask_due(Some(ASK_EVERY), true), "a new load");
        assert!(!ask_due(Some(ASK_REFRESH - Duration::from_millis(1)), false));
        assert!(ask_due(Some(ASK_REFRESH), false), "the refresh");
        const { assert!(ASK_REFRESH.as_secs() * 2 < ASK_EXPIRE.as_secs()) };
        let t0 = Instant::now();
        let mut p = Publisher::default();
        assert!(!p.asked(t0));
        p.ask(t0);
        let cur = vec![(1, 0, true)];
        assert!(p.asked(t0 + ASK_EXPIRE));
        assert!(!p.asked(t0 + ASK_EXPIRE + Duration::from_millis(1)), "the guest left");
        assert!(p.to_send(&cur, &cur, true, t0 + ASK_EXPIRE + Duration::from_secs(1)).is_empty(), "nothing after the expiry");
        p.ask(t0 + ASK_REFRESH);
        assert!(p.asked(t0 + ASK_EXPIRE + Duration::from_secs(1)), "asked again in time");
    }

    /// Review of build 24: every NPC sign of the guest's map that a host verdict names (its synced boss sign too) or
    /// that it added is watched, and its end is logged with a reason.
    #[test]
    fn a_watched_sign_that_goes_is_named() {
        let t0 = Instant::now();
        let fresh = |s: bool| Some((s, Duration::from_millis(200)));
        assert_eq!(gone_reason(3, 4, true, true, fresh(true)), "reset", "a load first");
        assert_eq!(gone_reason(4, 4, true, true, fresh(true)), "script delete");
        assert_eq!(gone_reason(4, 4, false, true, fresh(true)), "party");
        assert_eq!(gone_reason(4, 4, false, false, fresh(false)), "the host hides it too");
        assert_eq!(gone_reason(4, 4, false, false, fresh(true)), "the host still shows it");
        assert_eq!(gone_reason(4, 4, false, false, Some((true, FRESH + Duration::from_secs(1)))), "unknown");
        assert_eq!(gone_reason(4, 4, false, false, None), "unknown");
        let mut w = Watched::default();
        assert!(w.is_empty());
        w.seen(10000716, 5);
        w.seen(20, 5);
        w.seen_since(30, 4);
        w.seen_since(20, 2);
        w.summoned(10000716, t0);
        let lost = w.lost(&[20], 5, t0 + Duration::from_secs(1), |_| None);
        assert_eq!(lost, vec![(30, "reset"), (10000716, "party")]);
        assert!(w.lost(&[20], 5, t0, |_| None).is_empty(), "each end is logged once");
        // An answer heard long ago names nothing.
        w.seen(10000716, 6);
        assert_eq!(w.lost(&[], 6, t0 + GONE_WINDOW + Duration::from_secs(1), |_| None), vec![(20, "reset"), (10000716, "unknown")]);
        w.seen(7, 6);
        w.script_gone(7, t0);
        assert_eq!(w.lost(&[], 6, t0, |_| fresh(true)), vec![(7, "script delete")]);
        assert!(w.is_empty());
        // A copy this game deletes itself is forgotten: no gone line for it.
        w.seen(8, 6);
        w.forget(8);
        assert!(w.lost(&[], 6, t0, |_| None).is_empty());
    }

    /// Review of build 24: a placement that waits across loads writes its refusal once per reason.
    #[test]
    fn a_refusal_is_logged_once_per_reason() {
        let p = Placed { sign_type: 20, region: 1, summon_flag: 2, block: 3, dismiss_flag: 4, byte: 0 };
        let mut m = Mirror::default();
        m.placed(9, p);
        assert!(m.first_refusal(9, "block not loaded"));
        assert!(!m.first_refusal(9, "block not loaded"), "the next load: no line");
        assert!(m.first_refusal(9, "this game has the sign"), "a new reason");
        assert!(m.first_refusal(9, "block not loaded"));
        assert!(m.first_refusal(8, "block not loaded"), "per placement");
        m.gone(9);
        m.placed(9, p);
        assert!(m.first_refusal(9, "block not loaded"), "placed again: logged again");
    }
}
