//! Melina's offer accepted: the host's acceptance reaches the guest's own save whole (docs/plans/2026-12-06/
//! 06-melina-shared-outcome.md Part B, live switch `melina_share`; owner: shared progress, "Melina's Torrent", for both).
//!
//! Build 21's session (test 7) left the guest's own save with the whistle and none of the meeting or acceptance flags,
//! by three paths: 951 / 953 (event 950's own flags) came on 0.29 s after the host's rest reset, inside the load settle
//! window, and were never sent; 4680 / 4681 (Talk) reached only the guest's per-world view (the NPC quest blocks
//! 3100-4999 are not written home); the gift copy of lot 100000 put the whistle into its own save. At home its own
//! event 950 then played a first meeting, and Melina's talk found the whistle already owned (the NG+ line).
//!
//! - **The host**, when its grace talk awards lot 100000: one [`KIND_MELINA_DONE`] (`id` = the lot, `who` =
//!   `melina::encode`: its name and the bundle ids that read on in its game), then build 21's gift copy of the lot
//!   (review fix: a build 21 peer, or a guest with the switch off, still gets the whistle as in build 21; the progress
//!   gate delivers a sender's messages in order, so a guest that takes the bundle has it before the copy and skips the
//!   copy, [`gift_already_here`]).
//! - **A guest** keeps it pending (in memory with its owner, and in `pending-melina.txt` under its character's name)
//!   and, in the world with nothing loading or playing, takes it whole: the whistle first (the game's award, once), then
//!   each listed flag that reads off, in the world it is in and in its own save (the home setter in another's world).
//!   Done when every listed flag reads on in both. A pending bundle survives a load, a map exit, a cutscene and a
//!   restart (the file is read again at each load until its own character is in the world), and is taken only by the
//!   character that received it (another character loaded meanwhile drops it from memory and leaves its file line). It
//!   bypasses the load settle, the 90 s hold, the 3100-4999 rule and the NPC steps for its listed ids only.
//! - **A guest's own acceptance** in another's world (its own grace talk awarded the lot): 4680 / 4681 stay its own as
//!   flags (951 / 953 already did, the main story rule), and the same pending path keeps the whole accepted state in its
//!   own save. With live switch `melina_share_guest_first` (owner 2026-12-06, decision 2 reversed: "the guest accepting
//!   melinas offer themselves, should accept it for the host as well") it also sends ONE bundle to the host (never a gift
//!   copy: a whistle without the flags is the NG+ line). Without the switch nothing goes to the host (build 22). The
//!   triggers (guest-first review): the talk's award, the same award skipped by `items_both` (this save has the whistle
//!   already), and the talk's own 4680; one bundle per acceptance (`melina::guest_sends`). A send not answered by a
//!   bundle from that host is kept (`pending-melina-out.txt`) and sent again at each new link to the same host, at most
//!   `melina::SEND_TRIES_MAX` times.
//! - **The host**, given a guest's bundle (both switches on), keeps it pending under its own character's name, marked as
//!   a guest's (the file line too), and takes it by the same steps (its own world: plain quiet writes). Every take in this
//!   game's own world waits while its own grace conversation reads open (at most `melina::TALK_WAIT_MAX`), and its grace
//!   talk's award of the lot is skipped there once the save has the whistle (never a second one). Only a guest's
//!   acceptance that gave the host's save the acceptance shows the host's message and is passed on to its guests (the
//!   bundle, then the gift copy); the accepting guest finds both already there and skips them; a guest's take never
//!   sends. A second bundle for the same character merges into the pending one. 951 / 953 reaching the host this way is
//!   an owner-approved exception to PORT item 85 (main story host -> guest only), for the bundle's listed ids only.
//! - **A gift copy** of a lot whose own flag already reads on in this save is skipped (no second whistle).
//! - **The grace conversation's flags** (`melina::GRACE_TALK_IDS`) join the transient seed: never shared, never
//!   applied from another game, never written home, whatever each PC learned.
//!
//! Off: build 21 (the whistle as a gift copy, no bundle, the old seed, no double guard). A guest with the switch off
//! takes no bundle and gets the host's gift copy as in build 21.

use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

use unseamless_core::melina::{
    self, ACCEPTED, AwardStep, BUNDLE_IDS, Bundle, GRACE_TALK_IDS, MELINA_LOT, MET, Outgoing, Resend, Role, SEND_TRIES_MAX,
    TALK_WAIT_MAX, Take, TalkWait, WHISTLE_FLAG,
};
use unseamless_core::transport::PeerId;

use super::*;

/// `Progress` kind: the host accepted Melina's offer (`id` = the gift lot, `who` = `melina::encode`). Unknown to
/// build 21, which logs it as an unknown kind and ignores it.
pub(super) const KIND_MELINA_DONE: u8 = 35;
/// The acceptance's own Talk flags, kept by a guest in another's world (its own acceptance stays its own).
const ACCEPT_TALK: [u32; 2] = [4680, ACCEPTED];
/// A pending bundle that waits (a read failed, a write not taken) is looked at again after this time.
const RETRY: Duration = Duration::from_secs(2);
/// A gift copy of the lot from the sender of a bundle taken this long ago at most is the bundle's own copy (the host
/// sends it right after the bundle; the gate delivers them in order, normally in the same frame).
const GIFT_FOLLOWS: Duration = Duration::from_secs(60);
/// Lines of this module per session, at most (one cap line after).
const LINE_MAX: u32 = 80;
static LINES: AtomicU32 = AtomicU32::new(0);
/// "kept its own" / "refused" lines, at most.
const KEPT_MAX: u32 = 20;
static KEPT_LINES: AtomicU32 = AtomicU32::new(0);
static REFUSED_LINES: AtomicU32 = AtomicU32::new(0);
/// Lines of the guest-first path (`melina_share_guest_first`: sent, received by the host, passed on, answered, the
/// talk's award skipped), at most; one cap line after.
const GUEST_FIRST_MAX: u32 = 20;
static GUEST_FIRST_LINES: AtomicU32 = AtomicU32::new(0);
/// When this guest last sent its own acceptance to the host (another trigger within `melina::SEND_ONCE` is the same
/// acceptance).
static GUEST_SENT: Mutex<Option<Instant>> = Mutex::new(None);

/// This guest's acceptance sent to its host and not answered yet (`melina::Outgoing`), with its character.
struct Out {
    owner: String,
    out: Outgoing,
}

static OUT: Mutex<Option<Out>> = Mutex::new(None);
/// The tag (`melina::host_tag`) of the partner linked at the last look (0: none).
static LAST_LINK: AtomicU64 = AtomicU64::new(0);
/// A new link was seen: an unanswered send to that host goes again once this guest is in its world.
static RESEND_DUE: AtomicBool = AtomicBool::new(false);

struct Pending {
    bundle: Bundle,
    /// A guest's own acceptance this game took as the host (`melina_share_guest_first`; kept in the file line too): only
    /// such a take shows the host's message and is passed on.
    from_guest: bool,
    /// The character this bundle belongs to (`None`: the name did not read when it was kept; the next ready frame's
    /// character takes it and its file line).
    owner: Option<String>,
    /// This mod gave the whistle for this bundle (this run).
    whistle_given: bool,
    /// The "from {name} — the whistle ..." line was written.
    whistle_logged: bool,
    /// When a step last ended in a wait.
    waited_at: Option<Instant>,
    /// The last wait's reason (logged once per change).
    why: Option<String>,
    /// Each id's last write result (world, own save, why not): a line only when it changes.
    results: Vec<IdResult>,
    /// This take gave the save the acceptance (`melina::gives_acceptance`: the whistle, 951 or 4681 written).
    took: bool,
    /// Since when this game's own grace conversation has read open while the bundle waited (None: closed).
    talk_since: Option<Instant>,
}

/// One id's write result: (id, world ok, own save ok, why the own save refused it).
type IdResult = (u32, bool, bool, &'static str);

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
/// The load (`world_load::seq`) at which the pending file was last read (`u32::MAX`: never).
static FILE_LOAD: AtomicU32 = AtomicU32::new(u32::MAX);
/// The sender and time of the last bundle this game took (its gift copy that follows is skipped).
static BUNDLE_TAKEN: Mutex<Option<(PeerId, Instant)>> = Mutex::new(None);

// ---- docs/plans/2026-12-09b/07-riding-copies-in-place.md decision 3 (live switch `whistle_after_share`, PORT item 176)
//
// Research R3 (static, read-only): the whistle's horse call is the PlayerIns update's own summon (`0x140661030`): a
// special-effect state (0x150 on the player's +0x178 list, its last value kept in PlayerIns +0x69C bit 5) rising, then the
// game's character lookup of PlayerGameData +0x950 (this player's own horse character) and the summon pair
// `0x14065ED90` / `0x14065ACB0`. What a load supplies that a whistle given in the world lacks (the horse character
// behind +0x950, or a flag the special effect needs) was not found. So the switch gates a message only; horse_watch logs
// every whistle use with its outcome, for the next session's answer.

/// When this game was given the whistle in the world (`world_load::seq` then), for horse_watch's whistle line.
static WHISTLE_GIVEN_AT: Mutex<Option<(Instant, u32)>> = Mutex::new(None);
/// The whistle message was shown this run.
static WHISTLE_TOLD: AtomicBool = AtomicBool::new(false);
/// The whistle message (owner decision 8 of the 2026-12-09b plan).
pub(crate) const WHISTLE_TEXT: &str = "Torrent will answer your whistle after your next rest or travel.";

/// The whistle was given here in the world: kept for the whistle line, and (with `whistle_after_share`) the player is
/// told once a run.
fn whistle_given_here() {
    if let Ok(mut g) = WHISTLE_GIVEN_AT.lock() {
        *g = Some((Instant::now(), crate::world_load::seq()));
    }
    if crate::solo_rules::live_whistle_after_share() {
        if !WHISTLE_TOLD.swap(true, Ordering::Relaxed) {
            let shown = crate::coop_messages::show(WHISTLE_TEXT);
            log::info!("flag_sync: the whistle was given in the world - the player was told it answers after the next rest or travel (shown {shown}; whistle_after_share)");
        }
    } else {
        log::info!("flag_sync: the whistle was given in the world - nothing said (whistle_after_share is off)");
    }
}

/// For horse_watch's whistle line: whether the whistle was given here in the world, how long ago, and whether this game
/// loaded since (`None`: not given in the world this run).
pub(crate) fn whistle_given_text() -> String {
    match WHISTLE_GIVEN_AT.lock().ok().and_then(|g| *g) {
        Some((at, load)) => format!(
            "given in the world {:.0} s ago, this game loaded since: {}",
            at.elapsed().as_secs_f32(),
            if crate::world_load::seq() != load { "yes" } else { "no" }
        ),
        None => "not given in the world this run".to_string(),
    }
}

/// The acceptance flags 4680 / 4681 as this game reads them now (`?` unreadable), for horse_watch's whistle line.
pub(crate) fn whistle_flags_text() -> String {
    let v = |id: u32| match flag_value(id) {
        Some(true) => "on",
        Some(false) => "off",
        None => "?",
    };
    format!("flags 4680 {} / 4681 {}", v(4680), v(ACCEPTED))
}

fn share_on() -> bool {
    crate::solo_rules::live_melina_share()
}

/// Live switch `melina_share_guest_first` (with `melina_share`): a guest-first acceptance reaches the host too.
fn guest_first_on() -> bool {
    crate::solo_rules::live_melina_share_guest_first()
}

/// This game's part in the session for the bundle rules.
fn role_of(lobby: Option<LobbyState>) -> Role {
    match lobby {
        Some(LobbyState::Host) => Role::Host,
        Some(LobbyState::Client) => Role::Guest,
        _ => Role::Alone,
    }
}

fn guest_first_line(what: &str) -> bool {
    crate::door_watch::take_line(&GUEST_FIRST_LINES, GUEST_FIRST_MAX, what)
}

/// The bundle ids that read on in this game now.
fn ids_on_here() -> Vec<u32> {
    BUNDLE_IDS.iter().copied().filter(|id| flag_value(*id) == Some(true)).collect()
}

fn line(what: &str) -> bool {
    crate::door_watch::take_line(&LINES, LINE_MAX, what)
}

/// The ids the transient seed gains with the switch on (read once, when the learned list is first read: the switch,
/// and the switch file, so a switch set off in the file keeps build 21's seed for the run).
pub(super) fn seed_extra() -> &'static [u32] {
    seed_ids(share_on() && !crate::solo_rules::melina_share_off_at_start())
}

/// The seed's extra ids (pure).
fn seed_ids(on: bool) -> &'static [u32] {
    if on { &GRACE_TALK_IDS } else { &[] }
}

/// Whether a bundle is taken in this role (pure, `melina_share` on): by a guest; by the host only with
/// `melina_share_guest_first` (owner 2026-12-06), else the story goes host -> guest.
fn takes_bundle(lobby: Option<LobbyState>, guest_first: bool) -> bool {
    melina::takes_bundle(role_of(lobby), true, guest_first)
}

/// Whether a received gift copy is skipped (pure): with the switch on, when the lot's own flag already reads on in this
/// character's own save.
fn gift_copy_skipped(share_on: bool, own_flag: Option<bool>) -> bool {
    share_on && own_flag == Some(true)
}

/// Whether a gift copy of Melina's lot from `from` is the copy that follows a bundle this game took from the same
/// sender (pure): the bundle gives the whistle (first, before the flags), so the copy is not given as well.
fn gift_follows_bundle(taken: Option<(PeerId, Instant)>, lot: u32, from: PeerId, now: Instant) -> bool {
    lot == MELINA_LOT && taken.is_some_and(|(f, t)| f == from && now.saturating_duration_since(t) < GIFT_FOLLOWS)
}

/// Whether another game's story flag (or its off) is refused here (pure): a grace conversation flag, with the switch on.
fn refuses_grace_talk(kind: u8, id: u32, share_on: bool) -> bool {
    share_on && matches!(kind, KIND_STORY | KIND_STORY_OFF) && GRACE_TALK_IDS.contains(&id)
}

/// Whether the world mirror (world_mirror.rs) leaves a flag as it is on this guest: Melina's acceptance Talk flags
/// (4680, the accepted flag), which [`keeps_own`] keeps this guest's own, and the grace conversation's flags, each
/// game's own (both with the switch on).
pub(super) fn mirror_keeps(id: u32) -> bool {
    mirror_keeps_with(id, share_on())
}

/// [`mirror_keeps`] (pure).
fn mirror_keeps_with(id: u32, share_on: bool) -> bool {
    share_on && (ACCEPT_TALK.contains(&id) || GRACE_TALK_IDS.contains(&id))
}

/// Whether a flag this game set stays its own instead of being sent (pure): the acceptance's Talk flags on a guest in
/// another's world, with the switch on.
fn guest_keeps(id: u32, guest_away: bool, share_on: bool) -> bool {
    share_on && guest_away && ACCEPT_TALK.contains(&id)
}

/// Whether a pending bundle may be looked at now (pure): the player in the world, no load, no map exit, no cutscene, and
/// the game's flag manager, item manager (and, in another's world, its home setter) there.
fn ready_now(active: bool, in_load: bool, map_exit: Option<u8>, scene_busy: bool, managers: bool) -> bool {
    active && !in_load && map_exit.is_none_or(|s| s == 0) && !scene_busy && managers
}

/// What a pending bundle's owner means for the character in the world now (pure).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OwnerStep {
    /// The character's name does not read: wait.
    Wait,
    /// Kept with no name: this character takes it (and its file line).
    Adopt,
    /// This character's own bundle.
    Mine,
    /// Another character's: dropped from memory, its file line left for it.
    Other,
}

fn owner_step(owner: Option<&str>, me: Option<&str>) -> OwnerStep {
    match (owner, me) {
        (_, None) => OwnerStep::Wait,
        (None, Some(_)) => OwnerStep::Adopt,
        (Some(o), Some(m)) if o == m => OwnerStep::Mine,
        _ => OwnerStep::Other,
    }
}

/// Why the own save did not take a write (pure), in the order the home write path refuses it.
fn refusal_why(writable: bool, world_changes: bool, setter: bool) -> &'static str {
    if !writable {
        "not a flag the home setter writes"
    } else if !world_changes {
        "live switch world_changes is off"
    } else if !setter {
        "the game's home setter or getter is missing"
    } else {
        "the home setter's write does not read back"
    }
}

/// The per-id line's own-save words (pure).
fn own_save_text(world_type: u8, home_ok: bool, why: &str) -> String {
    match (world_type, home_ok) {
        (0, _) => "not needed".to_string(),
        (_, true) => "ok".to_string(),
        (_, false) => format!("no — {why}"),
    }
}

/// The host's share line (pure).
fn share_text(ids: &[u32]) -> String {
    format!("flag_sync: Melina's Torrent accepted here — sharing {ids:?} and the whistle")
}

/// The guest's send line (pure).
fn sent_text(ids: &[u32]) -> String {
    format!(
        "flag_sync: this guest accepted Melina's offer in another's world — kept whole in its own save and sent to the host {ids:?} with the whistle (live switch melina_share_guest_first; a build 21 host, or one with melina_share or melina_share_guest_first off, does not take it)"
    )
}

/// The host's line when a guest's bundle arrives (pure).
fn host_received_text(name: &str, ids: &[u32]) -> String {
    format!(
        "flag_sync: Melina's acceptance from {name} (a guest) received — {ids:?} and the whistle, kept until taken into this host's own save"
    )
}

/// The host's line when its take is done and passed on (pure).
fn passed_on_text(name: &str, ids: &[u32]) -> String {
    format!(
        "flag_sync: {name}'s acceptance of Melina's offer is in this host's own save — passed on to the guests: {ids:?}, then the whistle's gift copy"
    )
}

/// The host's on-screen message when its save got the acceptance from a guest (pure; short, plain words). Shown always
/// (as a far partner's grace discovery, `notice`; build 25 dropped the boss text for the game's own banner, spec
/// 2026-12-08/09), only for a guest's acceptance the host took
/// (`melina::finish`): the host never saw it happen, unlike an item copy the game's own popup announces (`quiet_items`).
fn host_notice_text(name: &str) -> String {
    format!("{name} accepted Melina's offer — Torrent's whistle is yours too")
}

/// The guest's line when it sends its acceptance again at a new link to the same host (pure).
fn resent_text(tries: u32) -> String {
    format!(
        "flag_sync: this guest's acceptance of Melina's offer sent to the host again (send {tries} of {SEND_TRIES_MAX}; no bundle came back from this host yet)"
    )
}

/// The guest's line when it stops sending (pure).
fn gave_up_text() -> String {
    format!(
        "flag_sync: this guest's acceptance of Melina's offer was sent to the host {SEND_TRIES_MAX} times with no bundle back — not sent again (a build 21 host, a host with melina_share or melina_share_guest_first off, or one that had it already)"
    )
}

/// This game's character name, `None` when it does not read (never [`own_name`]'s stand-in).
fn character_name() -> Option<String> {
    crate::sdk::with_instance::<GameDataMan, _>(|g| {
        let name = &g.main_player_game_data.character_name;
        let len = name.iter().position(|c| *c == 0).unwrap_or(name.len());
        String::from_utf16_lossy(&name[..len])
    })
    .filter(|n| !n.is_empty())
}

/// From flag_sync's setter hook (a flag this game set, about to be shared; `talk`: set by a talk script): true when it
/// stays this guest's own. The talk's own 4680 on a guest in another's world is also a trigger of its acceptance
/// (guest-first review: with the whistle already in its own save, the award never reaches [`on_award`]).
pub(super) fn keeps_own(id: u32, state: bool, talk: bool) -> bool {
    if !guest_keeps(id, lobby() == Some(LobbyState::Client) && world_type() != 0, share_on()) {
        return false;
    }
    if crate::door_watch::take_line(&KEPT_LINES, KEPT_MAX, "flag_sync: Melina acceptance flags kept") {
        log::info!(
            "flag_sync: Melina's acceptance flag {id} {} on this guest stays its own — not sent to the host",
            if state { "on" } else { "off" }
        );
    }
    if is_accept_trigger(id, state, talk) {
        guest_accepted("the talk set 4680");
    }
    true
}

/// Whether a flag set is the talk's own acceptance (pure): 4680 on, set by a talk script (build 21's host log: 4680
/// came on by Talk in the frame of the award; 4681 came 10 s earlier and also on a decline, so it is not a trigger).
fn is_accept_trigger(id: u32, state: bool, talk: bool) -> bool {
    id == 4680 && state && talk
}

/// A trigger of this guest's own acceptance other than the award (the award `items_both` skipped, the talk's 4680),
/// with `melina_share_guest_first`: the whole accepted state kept in its own save (as the award's path does) and one
/// bundle to the host (deduplicated with the award's).
fn guest_accepted(trigger: &str) {
    if !share_on() || !guest_first_on() || role_of(lobby()) != Role::Guest || world_type() == 0 {
        return;
    }
    let bundle = Bundle { name: own_name(), ids: BUNDLE_IDS.to_vec() };
    keep_pending(bundle.clone(), false);
    send_to_host(&bundle, trigger);
}

/// From the award hook, when `items_both` skipped an award before the original (this guest's own save already has the
/// lot's flag; game thread): Melina's lot from the grace talk is still this guest's acceptance (guest-first review).
pub(super) fn award_skipped(lot: u32, caller: usize) {
    if lot == MELINA_LOT && caller == RET_TALK_GIVE_ITEM {
        guest_accepted("the talk's award, skipped (this save has the whistle already)");
    }
}

/// One bundle to the host for this guest's acceptance, unless one was sent for it a moment ago or one to the same host
/// waits for its answer (`melina::guest_sends`); kept until a bundle comes back from that host.
fn send_to_host(bundle: &Bundle, trigger: &str) {
    let host = crate::coop::linked_peer().map(melina::host_tag).or(Some(LAST_LINK.load(Ordering::Relaxed)).filter(|t| *t != 0));
    let recent = GUEST_SENT.lock().ok().and_then(|s| *s).is_some_and(|t| t.elapsed() < melina::SEND_ONCE);
    let unanswered = OUT.lock().ok().is_some_and(|o| o.as_ref().is_some_and(|o| Some(o.out.host) == host));
    if !melina::guest_sends(role_of(lobby()), world_type() != 0, share_on(), guest_first_on(), recent, unanswered) {
        return;
    }
    if guest_first_line("flag_sync: guest-first Melina lines") {
        log::info!("{} — from {trigger}", sent_text(&bundle.ids));
    }
    crate::progress::report(KIND_MELINA_DONE, MELINA_LOT, melina::encode(bundle));
    if let Ok(mut s) = GUEST_SENT.lock() {
        *s = Some(Instant::now());
    }
    match (host, character_name()) {
        (Some(host), Some(owner)) => {
            let out = Outgoing { host, bundle: bundle.clone(), tries: 1 };
            write_out(&owner, Some(&out));
            if let Ok(mut o) = OUT.lock() {
                *o = Some(Out { owner, out });
            }
        }
        _ => {
            if guest_first_line("flag_sync: guest-first Melina lines") {
                log::info!("flag_sync: the sent acceptance is not kept for a resend (the host's link or this character's name did not read)");
            }
        }
    }
}

fn out_path() -> Option<std::path::PathBuf> {
    Some(crate::logger::active_log_dir()?.parent()?.join("pending-melina-out.txt"))
}

/// Write `owner`'s line of the outgoing file (`None`: take it out; the file goes when no line is left).
fn write_out(owner: &str, out: Option<&Outgoing>) {
    let Some(path) = out_path() else { return };
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let line = out.map(|o| melina::out_line(owner, o));
    let text = melina::replace_out_line(&old, owner, line.as_deref());
    let done = if text.is_empty() {
        if path.exists() { std::fs::remove_file(&path) } else { Ok(()) }
    } else {
        std::fs::write(&path, text)
    };
    if let Err(e) = done
        && guest_first_line("flag_sync: guest-first Melina lines")
    {
        log::warn!("flag_sync: the outgoing Melina file could not be updated ({e}); the send is kept this run only");
    }
}

/// Every frame (cheap: one atomic read of the link, one swap): a new link to a partner marks an unanswered send for a
/// look once this guest is in that host's world ([`resend_if_due`]).
fn note_link() {
    if !guest_first_on() {
        return;
    }
    let link = crate::coop::linked_peer().map(melina::host_tag).unwrap_or(0);
    if LAST_LINK.swap(link, Ordering::Relaxed) != link && link != 0 {
        RESEND_DUE.store(true, Ordering::Relaxed);
    }
}

/// Once per new link, on a guest in the host's world (`me`: this character): an unanswered send to the host now linked
/// goes again; after `SEND_TRIES_MAX` sends it is dropped. Memory first, else the file (a send from an earlier run).
fn resend_if_due(me: &str, world: u8) {
    if !RESEND_DUE.load(Ordering::Relaxed) {
        return;
    }
    match role_of(lobby()) {
        // The host has nothing to resend; a lobby state that does not read yet is looked at again.
        Role::Host => {
            RESEND_DUE.store(false, Ordering::Relaxed);
            return;
        }
        Role::Alone => return,
        Role::Guest if world == 0 => return,
        Role::Guest => {}
    }
    RESEND_DUE.store(false, Ordering::Relaxed);
    let link = LAST_LINK.load(Ordering::Relaxed);
    let mem = OUT.lock().ok().and_then(|o| o.as_ref().filter(|o| o.owner == me).map(|o| o.out.clone()));
    let Some(mut out) = mem.or_else(|| out_path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| melina::out_for(&t, me)))
    else {
        return;
    };
    match melina::resend_step(&out, link) {
        Resend::Keep => {}
        Resend::GiveUp => {
            if guest_first_line("flag_sync: guest-first Melina lines") {
                log::info!("{}", gave_up_text());
            }
            write_out(me, None);
            if let Ok(mut o) = OUT.lock() {
                *o = None;
            }
        }
        Resend::Send => {
            out.tries += 1;
            if guest_first_line("flag_sync: guest-first Melina lines") {
                log::info!("{}", resent_text(out.tries));
            }
            crate::progress::report(KIND_MELINA_DONE, MELINA_LOT, melina::encode(&out.bundle));
            write_out(me, Some(&out));
            if let Ok(mut o) = OUT.lock() {
                *o = Some(Out { owner: me.to_string(), out });
            }
        }
    }
}

/// From the award hook: a talk script gave `lot` (in a session; never an award of this mod's own: the hook returns before
/// this while `APPLYING` is set, and `melina::award_step` answers Ignore for one too). True when no gift copy is to be
/// sent (a guest's own acceptance); the host's bundle goes first and its gift copy follows (false).
pub(super) fn on_award(lot: u32) -> bool {
    let step = melina::award_step(
        lot,
        role_of(lobby()),
        world_type() != 0,
        share_on(),
        guest_first_on(),
        APPLYING.load(Ordering::Relaxed),
    );
    match step {
        AwardStep::Ignore => false,
        AwardStep::HostShares => {
            let ids = ids_on_here();
            log::info!("{}", share_text(&ids));
            crate::progress::report(KIND_MELINA_DONE, lot, melina::encode(&Bundle { name: own_name(), ids }));
            // Build 21's gift copy follows (a build 21 peer, or a guest with the switch off, takes it).
            false
        }
        AwardStep::GuestKeeps { send } => {
            // An acceptance follows the meeting: the whole accepted state goes into this character's own save.
            let bundle = Bundle { name: own_name(), ids: BUNDLE_IDS.to_vec() };
            keep_pending(bundle.clone(), false);
            if send {
                // Owner 2026-12-06 (decision 2 reversed): the host's own save gets it too. One bundle per acceptance (the
                // talk's 4680 is a trigger as well); no gift copy (a whistle without the flags is the NG+ line on the host).
                send_to_host(&bundle, "the talk's award");
            } else {
                log::info!(
                    "flag_sync: this guest accepted Melina's offer in another's world — kept whole in its own save, not sent to the host"
                );
            }
            true
        }
        AwardStep::GuestAtHome => {
            log::info!("flag_sync: this guest accepted Melina's offer in its own world — its own save has it; not sent to the host");
            true
        }
    }
}

/// From the award hook, before the award (game thread): true when the grace talk in this game's own world would give
/// Melina's whistle a second time (its own save already has the whistle's flag: a bundle taken first, the host's take
/// of a guest's acceptance or a pending line taken at home): the award is skipped. Cheap tests first (the lot, the
/// caller, the switches); then the world type and one flag read, only for Melina's lot from a talk.
pub(super) fn talk_award_is_double(lot: u32, caller: usize) -> bool {
    if lot != MELINA_LOT || caller != RET_TALK_GIVE_ITEM || !share_on() || !guest_first_on() {
        return false;
    }
    let own_world = world_type() == 0;
    if !own_world {
        return false;
    }
    let flag = lot_flag(MELINA_LOT).unwrap_or(WHISTLE_FLAG);
    if !melina::talk_award_is_double(lot, own_world, true, true, true, home_value(flag)) {
        return false;
    }
    if guest_first_line("flag_sync: guest-first Melina lines") {
        log::info!("flag_sync: the grace talk's award of lot {lot} skipped — this save already has the whistle (flag {flag})");
    }
    true
}

/// From flag_sync's receiver: another game's progress. True when this module took the event (nothing else applies it).
pub(super) fn on_event(e: &crate::progress::ProgressEvent, lobby: Option<LobbyState>) -> bool {
    if refuses_grace_talk(e.kind, e.id, share_on()) {
        if crate::door_watch::take_line(&REFUSED_LINES, KEPT_MAX, "flag_sync: grace conversation flags refused") {
            log::info!("flag_sync: grace conversation flag {} from {} not applied — each game's own grace talk drives it", e.id, e.who);
        }
        return true;
    }
    if e.kind != KIND_MELINA_DONE {
        return false;
    }
    // Review of build 23: the bundle's character need not be in this run's world (its copy may never load here), so its
    // name is learned for the log scrub before any line below prints it.
    if let Some(name) = bundle_name(&e.who) {
        crate::privacy::learn_name(name);
    }
    if !share_on() {
        if role_of(lobby) == Role::Host {
            // A guest's own acceptance (a guest sends no gift copy with it).
            log::info!("flag_sync: a Melina bundle from {} (a guest) not taken (live switch melina_share is off)", e.who);
        } else {
            log::info!(
                "flag_sync: a Melina bundle from {} not taken (live switch melina_share is off); the gift copy that follows gives the whistle as in build 21",
                e.who
            );
        }
        return true;
    }
    if !takes_bundle(lobby, guest_first_on()) {
        log::info!("flag_sync: a Melina bundle from a guest ignored (the story goes host -> guest; live switch melina_share_guest_first is off)");
        return true;
    }
    match melina::decode(&e.who) {
        // A guest's own acceptance, on the host (melina_share_guest_first): taken into its own save; never a gift copy
        // from a guest, so nothing is marked for one.
        Some(bundle) if role_of(lobby) == Role::Host => {
            if guest_first_line("flag_sync: guest-first Melina lines") {
                log::info!("{}", host_received_text(&bundle.name, &bundle.ids));
            }
            keep_pending(bundle, true);
        }
        Some(bundle) => {
            log::info!("flag_sync: Melina's acceptance from {} received — {:?} and the whistle, kept until taken", bundle.name, bundle.ids);
            // This guest sent its own acceptance to this host: the host's bundle is its answer (taken and passed on, or
            // its own acceptance at about the same time). The kept send is dropped; logged once per send.
            let answered = OUT.lock().ok().and_then(|mut o| {
                if melina::answers(o.as_ref().map(|o| &o.out), e.from) { o.take() } else { None }
            });
            if let Some(o) = answered {
                write_out(&o.owner, None);
                if guest_first_line("flag_sync: guest-first Melina lines") {
                    log::info!("flag_sync: the host's save has Melina's acceptance now (this guest sent its own) — nothing more to send");
                }
            }
            if let Ok(mut t) = BUNDLE_TAKEN.lock() {
                *t = Some((e.from, Instant::now()));
            }
            keep_pending(bundle, false);
        }
        None => log::warn!("flag_sync: a Melina bundle that does not read ({:?}) — not taken; the gift copy gives the whistle", e.who),
    }
    true
}

/// From the gift copy's arm: true when the copy of `lot` from `from` is skipped (the bundle just taken from the same
/// sender gives it, or this save already has it).
pub(super) fn gift_already_here(lot: u32, from: PeerId) -> bool {
    if !share_on() {
        return false;
    }
    let taken = BUNDLE_TAKEN.lock().ok().and_then(|t| *t);
    if gift_follows_bundle(taken, lot, from, Instant::now()) {
        log::info!("flag_sync: the gift copy of lot {lot} skipped — the Melina bundle taken from the same player gives the whistle");
        return true;
    }
    let Some(flag) = lot_flag(lot) else { return false };
    if !gift_copy_skipped(true, home_value(flag)) {
        return false;
    }
    log::info!("flag_sync: a gift copy of lot {lot} skipped — this save already has it (flag {flag})");
    true
}

fn pending_path() -> Option<std::path::PathBuf> {
    Some(crate::logger::active_log_dir()?.parent()?.join("pending-melina.txt"))
}

/// Write `owner`'s line of the pending file (`None`: take it out; the file goes when no line is left). Other
/// characters' lines stay.
fn write_line(owner: &str, line: Option<&str>) -> std::io::Result<()> {
    let Some(path) = pending_path() else { return Ok(()) };
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let text = melina::replace_line(&old, owner, line);
    if text.is_empty() {
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        return Ok(());
    }
    std::fs::write(&path, text)
}

fn keep_line(owner: &str, bundle: &Bundle, from_guest: bool) {
    if let Err(e) = write_line(owner, Some(&melina::file_entry(owner, bundle, from_guest))) {
        log::warn!("flag_sync: the pending Melina acceptance could not be kept in a file ({e}); it is taken this run only");
    }
}

fn fresh(bundle: Bundle, owner: Option<String>, from_guest: bool) -> Pending {
    Pending {
        bundle,
        from_guest,
        owner,
        whistle_given: false,
        whistle_logged: false,
        waited_at: None,
        why: None,
        results: Vec::new(),
        took: false,
        talk_since: None,
    }
}

/// Keep a bundle pending: in memory with its owner, and in the file under the owner's name (no name readable now: the
/// next ready frame's character takes both). A bundle for the character whose bundle is already pending merges into it
/// (`melina::merge`: the take under way keeps its whistle and its results; guest-first review); another character's
/// pending one is replaced in memory (its file line stays for it).
fn keep_pending(bundle: Bundle, from_guest: bool) {
    let owner = character_name();
    let mut kept = None;
    if let Ok(mut p) = PENDING.lock() {
        match p.as_mut() {
            Some(old) if old.owner == owner => {
                let (b, g) = melina::merge(&old.bundle, old.from_guest, &bundle, from_guest);
                old.bundle = b.clone();
                old.from_guest = g;
                kept = Some((b, g));
            }
            _ => {
                *p = Some(fresh(bundle.clone(), owner.clone(), from_guest));
                kept = Some((bundle, from_guest));
            }
        }
    }
    if let (Some(owner), Some((b, g))) = (&owner, kept) {
        keep_line(owner, &b, g);
    }
}

/// The character name a bundle's text carries (pure): what stands before its last `|` (as [`melina::decode`] reads it),
/// also when the ids after it do not read; a text without a `|` names nobody.
fn bundle_name(who: &str) -> Option<&str> {
    who.rsplit_once('|').map(|(name, _)| name)
}

/// Done: out of memory, and the owner's line out of the file.
fn clear_pending() {
    let owner = PENDING.lock().ok().and_then(|mut p| p.take()).and_then(|p| p.owner);
    if let Some(owner) = owner
        && let Err(e) = write_line(&owner, None)
    {
        log::warn!("flag_sync: the pending Melina file could not be updated ({e})");
    }
}

/// Once per load with nothing pending in memory: a pending file line for this character is taken up (a bundle the last
/// run, or this character before a switch, did not finish). One read of a small file per load.
fn read_file_once_per_load(me: &str) {
    let load = crate::world_load::seq();
    if FILE_LOAD.swap(load, Ordering::Relaxed) == load {
        return;
    }
    let Some(text) = pending_path().and_then(|p| std::fs::read_to_string(p).ok()) else { return };
    match melina::entry_for(&text, me) {
        Some((bundle, from_guest)) => {
            // Review of build 23: kept from an earlier run, its player need not be in this one (learned before it prints).
            crate::privacy::learn_name(&bundle.name);
            log::info!("flag_sync: a pending Melina acceptance from {} found for this character — taken now", bundle.name);
            if let Ok(mut p) = PENDING.lock() {
                *p = Some(fresh(bundle, Some(me.to_string()), from_guest));
            }
        }
        None => {
            if line("flag_sync: pending Melina lines") {
                log::info!("flag_sync: the pending Melina file holds nothing for this character — left for the others");
            }
        }
    }
}

/// The game's managers this module needs (the flag manager armed, MapItemMan, the home setter in another's world).
fn managers_ready(world: u8) -> bool {
    let base = BASE.load(Ordering::Relaxed);
    ARMED.load(Ordering::Relaxed)
        && peek::<usize>(base + FLAG_MAN_OFFSET) >= 0x10000
        && peek::<usize>(base + MAP_ITEM_MAN_OFFSET) >= 0x10000
        && (world == 0 || home_functions().is_some())
}

/// Per frame on the game thread (flag_sync's tick): a pending bundle is taken when the game is ready.
pub(super) fn tick() {
    if !share_on() {
        return;
    }
    note_link();
    // Nothing pending, the file already read in this load and no resend to look at: nothing to do (one lock and two
    // loads a frame).
    let idle = PENDING.lock().map(|p| p.is_none()).unwrap_or(true);
    if idle && FILE_LOAD.load(Ordering::Relaxed) == crate::world_load::seq() && !RESEND_DUE.load(Ordering::Relaxed) {
        return;
    }
    let active = crate::sdk::with_active_main_player(|_| ()).is_some();
    let world = world_type();
    let ready = ready_now(
        active,
        crate::join_speed::in_load(),
        crate::join_speed::map_exit_state(),
        crate::cutscene_watch::scene_busy(),
        managers_ready(world),
    );
    if !ready {
        return;
    }
    let Some(me) = character_name() else { return };
    resend_if_due(&me, world);
    if idle {
        read_file_once_per_load(&me);
    }
    // Copy out what the step needs; no lock is held across a game call.
    let Some((bundle, from_guest, owner, given, logged, waited_at, talk_since)) = PENDING.lock().ok().and_then(|p| {
        p.as_ref()
            .map(|p| (p.bundle.clone(), p.from_guest, p.owner.clone(), p.whistle_given, p.whistle_logged, p.waited_at, p.talk_since))
    }) else {
        return;
    };
    match owner_step(owner.as_deref(), Some(&me)) {
        OwnerStep::Wait => return,
        OwnerStep::Mine => {}
        OwnerStep::Adopt => {
            keep_line(&me, &bundle, from_guest);
            update(|p| p.owner = Some(me.clone()));
        }
        OwnerStep::Other => {
            // Another character's bundle: never applied here. Its file line stays for it; this character's own line
            // (if any) is read now.
            log::info!(
                "flag_sync: the pending Melina acceptance belongs to another character — left in the file for it, not taken here"
            );
            if let Ok(mut p) = PENDING.lock() {
                *p = None;
            }
            FILE_LOAD.store(u32::MAX, Ordering::Relaxed);
            read_file_once_per_load(&me);
            return;
        }
    }
    if waited_at.is_some_and(|t| t.elapsed() < RETRY) {
        return;
    }
    let guest_first = guest_first_on();
    // In this game's own world (the host taking a guest's acceptance, or a pending line taken at home), with
    // `melina_share_guest_first`: never in the middle of its own grace conversation (Melina's offer may be running; its
    // talk would meet a half-written state). Waits while a conversation flag reads on, at most TALK_WAIT_MAX; the talk's
    // own award there is skipped once the whistle is here ([`talk_award_is_double`], any own-world game).
    let open = if world == 0 && guest_first { melina::talk_open(GRACE_TALK_IDS.iter().map(|id| flag_value(*id))) } else { None };
    let (since, verdict) = melina::talk_wait(world == 0, guest_first, open, talk_since, Instant::now());
    update(|p| p.talk_since = since);
    match verdict {
        TalkWait::Open => {
            wait("this game's own grace conversation is open; taken once it closes");
            return;
        }
        TalkWait::GoAhead => wait_note(&format!(
            "this game's own grace conversation has read open for {} s; taken now (its award of the whistle is skipped once the whistle is here)",
            TALK_WAIT_MAX.as_secs()
        )),
        TalkWait::NotWatched | TalkWait::Closed => {}
    }
    let whistle_flag = lot_flag(MELINA_LOT).unwrap_or(WHISTLE_FLAG);
    let own = |id: u32| {
        let here = flag_value(id)?;
        let home = if world == 0 { here } else { home_value(id)? };
        Some(here && home)
    };
    match melina::receive(home_value(MET), home_value(ACCEPTED), home_value(whistle_flag), given, &bundle.ids, own) {
        Take::AlreadyAccepted => {
            log::info!("flag_sync: Melina's acceptance already in this save — nothing taken");
            clear_pending();
        }
        Take::NeedWhistle => {
            award_lot(MELINA_LOT);
            log::info!("flag_sync: Melina's acceptance from {} — the whistle given", bundle.name);
            whistle_given_here();
            // A guest's message as before (at home too); a guest's acceptance the host took shows the host's message when
            // the take is done, below.
            if melina::whistle_item_notice(guest_first, from_guest) {
                item_notice(format!("{} accepted Melina's offer — Torrent is yours too", bundle.name));
            }
            update(|p| {
                p.whistle_given = true;
                p.whistle_logged = true;
                p.took = true;
            });
        }
        Take::WaitWhistle => {
            let why = if given { "the whistle given does not read in this save yet" } else { "a flag could not be read" };
            wait(why);
        }
        Take::Write(ids) => {
            if !logged {
                log::info!("flag_sync: Melina's acceptance from {} — the whistle already here", bundle.name);
                update(|p| p.whistle_logged = true);
            }
            if melina::gives_acceptance(false, &ids) {
                update(|p| p.took = true);
            }
            for id in ids {
                // Quiet (the game's own receive shape): nothing goes on the game's list of flags to send.
                let world_ok = flag_value(id) == Some(true) || (set_flag_quiet(id, true) && flag_value(id) == Some(true));
                let home_ok = world == 0 || home_write(id, true);
                // Why the own save did not take it (the spec's disproof needs the reason, not only "no").
                let why = if home_ok {
                    ""
                } else {
                    refusal_why(home_writable(id), crate::solo_rules::live_world_changes(), home_functions().is_some())
                };
                let mut changed = false;
                update(|p| changed = note_result(&mut p.results, (id, world_ok, home_ok, why)));
                if changed && line("flag_sync: Melina acceptance lines") {
                    log::info!(
                        "flag_sync: Melina {id} on (world {}, own save {})",
                        if world_ok { "ok" } else { "no" },
                        own_save_text(world, home_ok, why)
                    );
                }
            }
            let left: Vec<u32> = bundle.ids.iter().copied().filter(|id| own(*id) != Some(true)).collect();
            if left.is_empty() {
                log::info!("flag_sync: Melina's acceptance complete");
                let took = PENDING.lock().ok().and_then(|p| p.as_ref().map(|p| p.took)).unwrap_or(false);
                clear_pending();
                // Only a guest's acceptance this game took as the host, and only when the take gave its save the
                // acceptance: the host's message (also when that guest has left, or after a restart), and while hosting
                // the pass-on to its guests.
                let end = melina::finish(role_of(lobby()), share_on(), guest_first, from_guest, took);
                if end.host_notice {
                    notice(host_notice_text(&bundle.name));
                }
                if end.pass_on {
                    pass_on(&bundle.name);
                }
            } else {
                wait(&format!("{left:?} not on in the world and the own save"));
            }
        }
    }
}

/// The host's take of a guest's acceptance is done (in a session): its own host-first path to every guest (the bundle of
/// the ids on here, then build 21's gift copy). The accepting guest finds both already there (the bundle's
/// step answers AlreadyAccepted, the copy is skipped after the bundle or by the whistle's flag in its save); another
/// guest takes them once; a guest's take never sends anything, so nothing loops.
fn pass_on(name: &str) {
    let ids = ids_on_here();
    if guest_first_line("flag_sync: guest-first Melina lines") {
        log::info!("{}", passed_on_text(name, &ids));
    }
    crate::progress::report(KIND_MELINA_DONE, MELINA_LOT, melina::encode(&Bundle { name: own_name(), ids }));
    crate::progress::report(KIND_GIFT, MELINA_LOT, own_name());
}

/// Keep an id's write result (pure): true when it is new or changed (its line is written then).
fn note_result(results: &mut Vec<IdResult>, now: IdResult) -> bool {
    match results.iter_mut().find(|r| r.0 == now.0) {
        Some(r) if *r == now => false,
        Some(r) => {
            *r = now;
            true
        }
        None => {
            results.push(now);
            true
        }
    }
}

fn update(f: impl FnOnce(&mut Pending)) {
    if let Ok(mut p) = PENDING.lock()
        && let Some(p) = p.as_mut()
    {
        f(p);
    }
}

/// A step that ends in a wait: looked at again after [`RETRY`]; the reason logged once per change.
fn wait(why: &str) {
    let mut changed = false;
    update(|p| {
        p.waited_at = Some(Instant::now());
        if p.why.as_deref() != Some(why) {
            p.why = Some(why.to_string());
            changed = true;
        }
    });
    if changed && line("flag_sync: Melina acceptance lines") {
        log::info!("flag_sync: Melina's acceptance pending ({why}); kept for the next frame / start");
    }
}

/// A note on the step that does not wait (logged once per change of reason, as [`wait`]'s).
fn wait_note(why: &str) {
    let mut changed = false;
    update(|p| {
        if p.why.as_deref() != Some(why) {
            p.why = Some(why.to_string());
            changed = true;
        }
    });
    if changed && line("flag_sync: Melina acceptance lines") {
        log::info!("flag_sync: Melina's acceptance: {why}");
    }
}

#[cfg(test)]
mod melina_share_tests {
    use super::*;

    /// docs/plans/2026-12-07c/08-world-mirror-npcs.md decision 3: the mirror never writes the acceptance's Talk flags or
    /// the grace conversation's; with the switch off it keeps nothing of Melina's (build 23 had no mirror).
    #[test]
    fn the_mirror_keeps_the_acceptance_and_grace_talk_flags() {
        assert!(mirror_keeps_with(4680, true) && mirror_keeps_with(ACCEPTED, true) && mirror_keeps_with(4651, true));
        assert!(!mirror_keeps_with(4680, false));
        assert!(!mirror_keeps_with(3265, true) && !mirror_keeps_with(10_009_514, true));
    }

    /// docs/plans/2026-12-06/06-melina-shared-outcome.md: a received gift copy is skipped only with the switch on and
    /// the lot's own flag on in this save (unknown: given, as build 21).
    #[test]
    fn a_gift_copy_is_skipped_when_the_lot_flag_is_on() {
        assert!(gift_copy_skipped(true, Some(true)));
        assert!(!gift_copy_skipped(true, Some(false)));
        assert!(!gift_copy_skipped(true, None));
        assert!(!gift_copy_skipped(false, Some(true)), "switch off: build 21's copy");
    }

    /// Review fix: the host sends build 21's gift copy after the bundle. A guest that took the bundle from the same
    /// sender skips that copy (the bundle gives the whistle first); any other copy, an old one, or another lot is not
    /// skipped by this rule (a build 21 host, a bundle that did not read, a guest with the switch off).
    #[test]
    fn the_gift_copy_after_a_taken_bundle_is_skipped() {
        let t = Instant::now();
        assert!(gift_follows_bundle(Some((7, t)), MELINA_LOT, 7, t));
        assert!(gift_follows_bundle(Some((7, t)), MELINA_LOT, 7, t + Duration::from_secs(59)));
        assert!(!gift_follows_bundle(Some((7, t)), MELINA_LOT, 7, t + GIFT_FOLLOWS), "an old bundle");
        assert!(!gift_follows_bundle(Some((7, t)), MELINA_LOT, 8, t), "another sender");
        assert!(!gift_follows_bundle(Some((7, t)), 100_010, 7, t), "another lot");
        assert!(!gift_follows_bundle(None, MELINA_LOT, 7, t), "no bundle taken: build 21's copy");
    }

    /// Review fix: a pending bundle is applied only to the character that received it.
    #[test]
    fn a_pending_bundle_is_taken_only_by_its_own_character() {
        assert_eq!(owner_step(Some("Tarnished"), Some("Tarnished")), OwnerStep::Mine);
        assert_eq!(owner_step(Some("Tarnished"), Some("Second")), OwnerStep::Other);
        assert_eq!(owner_step(None, Some("Second")), OwnerStep::Adopt);
        assert_eq!(owner_step(Some("Tarnished"), None), OwnerStep::Wait);
        assert_eq!(owner_step(None, None), OwnerStep::Wait);
    }

    /// Review fix: an own-save "no" says why, in the order the home write path refuses.
    #[test]
    fn an_own_save_refusal_says_why() {
        assert_eq!(refusal_why(false, true, true), "not a flag the home setter writes");
        assert_eq!(refusal_why(true, false, true), "live switch world_changes is off");
        assert_eq!(refusal_why(true, false, false), "live switch world_changes is off");
        assert_eq!(refusal_why(true, true, false), "the game's home setter or getter is missing");
        assert_eq!(refusal_why(true, true, true), "the home setter's write does not read back");
        assert_eq!(own_save_text(0, false, "x"), "not needed");
        assert_eq!(own_save_text(1, true, ""), "ok");
        assert_eq!(own_save_text(1, false, "live switch world_changes is off"), "no — live switch world_changes is off");
    }

    /// The ten grace conversation ids join the transient seed with the switch on (none with it off), and are refused
    /// from another game as story flags or offs.
    #[test]
    fn the_transient_seed_holds_the_ten_grace_conversation_ids() {
        assert!(crate::solo_rules::live_melina_share());
        assert!(seed_ids(false).is_empty(), "switch off at start: build 21's seed");
        let extra = seed_ids(true);
        assert_eq!(extra.len(), 10);
        for id in [4651, 4652, 4653, 4655, 4656, 4698, 9000, 9001, 9020, 9021] {
            assert!(extra.contains(&id), "{id}");
            assert!(!TRANSIENT_SEED.contains(&id), "{id} was not in build 21's seed");
            assert!(refuses_grace_talk(KIND_STORY, id, true));
            assert!(refuses_grace_talk(KIND_STORY_OFF, id, true));
            assert!(!refuses_grace_talk(KIND_STORY, id, false), "switch off: build 21");
        }
        assert!(!refuses_grace_talk(KIND_STORY, 4681, true), "the acceptance is progress");
        assert!(!refuses_grace_talk(KIND_OBJECT, 9000, true));
    }

    /// A guest takes a bundle; a host ignores one unless `melina_share_guest_first` is on (owner 2026-12-06, decision 2
    /// reversed); a game not in a session never takes one.
    #[test]
    fn a_host_ignores_a_guests_bundle() {
        assert!(takes_bundle(Some(LobbyState::Client), false));
        assert!(!takes_bundle(Some(LobbyState::Host), false), "switch off: build 22");
        assert!(takes_bundle(Some(LobbyState::Host), true));
        assert!(!takes_bundle(None, true));
        assert_eq!(role_of(Some(LobbyState::Host)), Role::Host);
        assert_eq!(role_of(Some(LobbyState::Client)), Role::Guest);
        assert_eq!(role_of(None), Role::Alone);
    }

    /// The guest-first lines read as documented (docs/plans/2026-12-06/06-melina-shared-outcome.md, "Owner decision 2
    /// reversed"), and the switch starts on.
    #[test]
    fn the_guest_first_lines_read_as_documented() {
        assert!(crate::solo_rules::live_melina_share_guest_first());
        assert_eq!(
            sent_text(&BUNDLE_IDS),
            "flag_sync: this guest accepted Melina's offer in another's world — kept whole in its own save and sent to the host [951, 953, 4680, 4681] with the whistle (live switch melina_share_guest_first; a build 21 host, or one with melina_share or melina_share_guest_first off, does not take it)"
        );
        assert_eq!(
            host_received_text("G", &BUNDLE_IDS),
            "flag_sync: Melina's acceptance from G (a guest) received — [951, 953, 4680, 4681] and the whistle, kept until taken into this host's own save"
        );
        assert_eq!(
            passed_on_text("G", &BUNDLE_IDS),
            "flag_sync: G's acceptance of Melina's offer is in this host's own save — passed on to the guests: [951, 953, 4680, 4681], then the whistle's gift copy"
        );
        assert_eq!(host_notice_text("G"), "G accepted Melina's offer — Torrent's whistle is yours too");
        assert_eq!(
            resent_text(2),
            "flag_sync: this guest's acceptance of Melina's offer sent to the host again (send 2 of 5; no bundle came back from this host yet)"
        );
        assert_eq!(
            gave_up_text(),
            "flag_sync: this guest's acceptance of Melina's offer was sent to the host 5 times with no bundle back — not sent again (a build 21 host, a host with melina_share or melina_share_guest_first off, or one that had it already)"
        );
    }

    /// Guest-first review: the talk's own 4680 on is a trigger of the guest's acceptance; 4681 (also set on a decline),
    /// an off, or a 4680 that came from elsewhere (an event script, the network) is not.
    #[test]
    fn only_the_talks_own_4680_is_an_acceptance_trigger() {
        assert!(is_accept_trigger(4680, true, true));
        assert!(!is_accept_trigger(4680, false, true));
        assert!(!is_accept_trigger(4680, true, false));
        assert!(!is_accept_trigger(4681, true, true));
        assert!(!is_accept_trigger(951, true, true));
    }

    /// The pass-on's gift copy reaches the accepting guest right after the pass-on's bundle from the same sender: skipped
    /// (and by the whistle's flag in its own save even without the bundle mark); the host's award of its own take never
    /// reaches on_award (APPLYING; `award_step` answers Ignore).
    #[test]
    fn the_accepting_guest_skips_the_pass_ons_copy() {
        let t = Instant::now();
        assert!(gift_follows_bundle(Some((1, t)), MELINA_LOT, 1, t));
        assert!(gift_copy_skipped(true, Some(true)));
        assert_eq!(melina::award_step(MELINA_LOT, Role::Host, false, true, true, true), AwardStep::Ignore);
    }

    /// A guest in another's world keeps its own acceptance flags; at home, or with the switch off, they go as before.
    #[test]
    fn a_guests_own_acceptance_flags_stay_its_own() {
        assert!(guest_keeps(4681, true, true));
        assert!(guest_keeps(4680, true, true));
        assert!(!guest_keeps(4681, false, true), "at home, or the host");
        assert!(!guest_keeps(4681, true, false), "switch off");
        assert!(!guest_keeps(951, true, true), "951 / 953 follow the main story rule (guest_story_choice)");
    }

    /// A bundle waits through a load, a map exit, a cutscene and a missing manager.
    #[test]
    fn a_bundle_waits_for_the_world() {
        assert!(ready_now(true, false, Some(0), false, true));
        assert!(ready_now(true, false, None, false, true));
        assert!(!ready_now(false, false, Some(0), false, true), "not in the world");
        assert!(!ready_now(true, true, Some(0), false, true), "a load");
        assert!(!ready_now(true, false, Some(3), false, true), "a map exit");
        assert!(!ready_now(true, false, Some(0), true, true), "a cutscene");
        assert!(!ready_now(true, false, Some(0), false, false), "a manager missing");
    }

    /// Review of build 23: the name a bundle's text carries is found for the log scrub, also in a text whose ids do not
    /// read. Made-up names only.
    #[test]
    fn a_bundles_name_is_found_before_it_is_logged() {
        assert_eq!(bundle_name("Ysolde Varr|951,953"), Some("Ysolde Varr"));
        assert_eq!(bundle_name("Ysolde Varr|"), Some("Ysolde Varr"));
        assert_eq!(bundle_name("Ysolde Varr|x,y"), Some("Ysolde Varr"), "ids that do not read");
        assert_eq!(bundle_name("Ysolde Varr"), None);
        let b = Bundle { name: "Ysolde Varr".to_string(), ids: BUNDLE_IDS.to_vec() };
        assert_eq!(bundle_name(&melina::encode(&b)), Some(b.name.as_str()));
    }

    /// A retried write logs its id again only when the result (or the refusal's reason) changed.
    #[test]
    fn a_retried_write_logs_only_a_change() {
        let mut r = Vec::new();
        assert!(note_result(&mut r, (951, true, false, "live switch world_changes is off")));
        assert!(!note_result(&mut r, (951, true, false, "live switch world_changes is off")));
        assert!(note_result(&mut r, (4681, true, false, "x")));
        assert!(note_result(&mut r, (951, true, false, "the home setter's write does not read back")));
        assert!(note_result(&mut r, (951, true, true, "")));
        assert_eq!(r, [(951, true, true, ""), (4681, true, false, "x")]);
    }

    /// The share and per-id lines read as specified.
    #[test]
    fn the_lines_read_as_specified() {
        assert_eq!(
            share_text(&BUNDLE_IDS),
            "flag_sync: Melina's Torrent accepted here — sharing [951, 953, 4680, 4681] and the whistle"
        );
        assert_eq!(KIND_MELINA_DONE, 35);
        // Not one of flag_sync's other kinds (2..=31, 40..=47) or the cutscene end (33).
        assert!(!(2..=33).contains(&KIND_MELINA_DONE) && !(40..=47).contains(&KIND_MELINA_DONE));
    }
}
