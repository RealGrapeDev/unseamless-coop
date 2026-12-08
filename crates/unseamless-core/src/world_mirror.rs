//! The host's world reaches the guest: NPC spot flags and quest steps the game never sends (docs/plans/2026-12-07c/
//! 08-world-mirror-npcs.md, PORT item 133, live switches `world_mirror` and `presence_diff`): the pure decisions and the
//! message formats behind the cdylib's `world_mirror.rs`.
//!
//! Build 23's playthrough: Gostoc stayed hidden on the guest at Stormveil. His setup event shows him only when one of the
//! quest flags 3265-3268 and the map-block spot flag 10009514 are on in the world it runs in; on the guest the spot flag
//! never reached its view of the host's world: the join packet carries no map-block flags, the game's own flag sync
//! never sends an id whose thousands digit is 9 (its list filter takes digits 2, 3 and 5 only), and flag_sync's learner
//! marked the id temporary after a "range off, then one on" in one frame.
//!
//! Static analysis of 2.7.2.0 (read-only, PORT item 133): a flag group is `id / 1000`; the flag manager's group map
//! (`+0x38`) points each group at the own save's block (node type 1) or at a per-world buffer (type 2). Flag world mode 1
//! (a guest in another's world, `0x1405D1AF0`) points the global groups 0-9 and 60-99 and, for every map block of the
//! manager's block list, the digit groups 0, 2, 4, 5, 7, 8 and 9 at the per-world buffers of `+0x158` when that tree
//! holds one (then sets 6-8 and 60-89 back to the own save); mode 0 points them all back at the save. A block's group
//! is `((((a * 10 + b) * 100 + c) * 100 + d) * 10 + digit` (`0x1405CC180`) with (a, b, c, d) = (0, 0, area, block) for a
//! legacy map `mAA_BB` and (1, 0, x, y) / (2, 0, x, y) for an `m60` / `m61` tile `_x_y_00` (`0x1405D4D80`: area 60 is
//! a = 1, area 61 is a = 2).

/// Bytes of one flag group (1000 flags, the manager's `+0x20`).
pub const GROUP_BYTES: usize = 125;
/// Flags in one group (the manager's `+0x1C`).
pub const GROUP_FLAGS: u32 = 1000;
/// The NPC quest blocks 3100-4999 (global groups 3 and 4): per-world buffers on a guest, filled only by the join packet.
pub const QUEST_GROUPS: [u32; 2] = [3, 4];
/// The thousands digit of a map block's NPC spot flags (10009514: Gostoc's spot at Stormveil).
pub const SPOT_DIGIT: u32 = 9;
/// A guest waits this long for the host's answer to an ask before it asks again.
pub const ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(3);
/// Asks sent at most per trigger (the first and two more), then one line.
pub const ASK_TRIES: u8 = 3;
/// The host re-reads the asked groups and sends the changed ones at most this often.
pub const PUSH_EVERY: std::time::Duration = std::time::Duration::from_millis(500);
/// A flag this guest changed this recently is not mirrored (its talk flags on their way to the host).
pub const RECENT: std::time::Duration = std::time::Duration::from_secs(5);
/// The guest's presence diff runs this long after a mirror.
pub const DIFF_AFTER: std::time::Duration = std::time::Duration::from_secs(10);
/// Presence diff lines per load.
pub const DIFF_LINES_PER_LOAD: usize = 20;
/// The longest `who` text a chunk of ours uses (the protocol cuts at 256 bytes).
pub const CHUNK_MAX: usize = 240;
/// Hex digits of a group's first half (63 bytes); the second half holds the other 62.
const HALF_HEX: usize = 126;

/// Spec docs/plans/2026-12-08/10-world-mirror-without-hitches.md (live switch `mirror_cheap_reads`, PORT item 152): the
/// host re-reads the asked groups at most this often (build 24: [`PUSH_EVERY`]); a load in its world re-reads sooner,
/// never before [`PUSH_EVERY`].
pub const HOST_REREAD_EVERY: std::time::Duration = std::time::Duration::from_secs(5);
/// Ranges of the flag manager's heap a game learns per (mode switches, load), one OS query each (PORT item 152: every
/// slow query of build 24's world_mirror on one PC lay in ONE committed run, so one query normally covers it).
pub const HEAP_RANGES_MAX: usize = 4;
/// Nodes of the per-world tree (`+0x158`) read at most. PORT item 152: the game's own setup (`0x1405D24E0`) looks up
/// 10,000 keys in that tree (the groups 90000-99999) besides the global and map groups, so build 24's cap of 8192 cut
/// every walk short and every group read "not per-world".
pub const WORLD_TREE_MAX: usize = 1 << 17;
/// Build 24's cap: `mirror_cheap_reads` off walks as build 24 did, so the switch off never writes where build 24 did not
/// (spec 10 review: the first live per-world writes come with the switch, not under it).
pub const WORLD_TREE_MAX_OLD: usize = 8192;
/// A walk stopped by the OS budget is tried again after this long (one learning query waits for `os_check_budget`'s
/// 0.5 s count); a walk stopped by an address outside the heap or an unreadable node after [`TREE_RETRY`].
pub const TREE_BUSY_RETRY: std::time::Duration = std::time::Duration::from_millis(500);
pub const TREE_RETRY: std::time::Duration = std::time::Duration::from_secs(2);

/// Whether `[addr, addr + len)` lies inside one of the learned ranges `[base, end)` (pure): the only memory world_mirror
/// reads with `mirror_cheap_reads` on; anything else is not read.
pub fn in_ranges(ranges: &[(usize, usize)], addr: usize, len: usize) -> bool {
    let Some(last) = addr.checked_add(len) else { return false };
    addr >= 0x10000 && ranges.iter().any(|&(base, end)| addr >= base && last <= end)
}

/// Keep a range the OS reported (pure): the same end is the same run of pages (the OS reports from the asked page to the
/// run's end), so the lower start is kept; else a new range while under [`HEAP_RANGES_MAX`]. Whether it was kept.
pub fn learn_range(ranges: &mut Vec<(usize, usize)>, base: usize, end: usize) -> bool {
    if base < 0x10000 || base >= end {
        return false;
    }
    if let Some(same) = ranges.iter_mut().find(|r| r.1 == end) {
        same.0 = same.0.min(base);
        return true;
    }
    if ranges.len() >= HEAP_RANGES_MAX {
        return false;
    }
    ranges.push((base, end));
    true
}

/// The key world_mirror's memory answers are kept under (pure): (mode switches, load). Build 24 (`cheap` off) added
/// draw_watch's generation, which has nothing to do with the flag heap and cleared the answers at every world reset.
pub fn cache_key(mode_switches: u32, load: u32, draw_generation: u32, cheap: bool) -> (u32, u32, u32) {
    (mode_switches, load, if cheap { 0 } else { draw_generation })
}

/// Whether the host re-reads the asked groups now (pure): never read yet, [`HOST_REREAD_EVERY`] since the last read, or a
/// load in its world since then and at least [`PUSH_EVERY`] ago.
pub fn host_reread_due(since_last: Option<std::time::Duration>, loaded_since: bool) -> bool {
    since_last.is_none_or(|d| d >= HOST_REREAD_EVERY || (loaded_since && d >= PUSH_EVERY))
}

/// Why a group of the host's answer is not written on a guest (its skip line names it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GroupSkip {
    /// The flag world mode is not 1 (not in another's world).
    NotMode1,
    /// The group map holds no node for it.
    NodeMissing,
    /// Its node is the own save's block (type 1) or grace_map's overlay: a write would reach this player's own save.
    NotPerWorldNode,
    /// Its node is a type-2 buffer the per-world tree does not hold.
    NotInTree,
    /// The per-world tree could not be read whole.
    TreeUnreadable,
    /// An address on the way lies outside the learned flag heap (not read).
    OutsideHeap,
    /// The group's buffer itself could not be read (`mirror_cheap_reads` off: the OS called it unreadable).
    BufferUnreadable,
}

impl GroupSkip {
    pub fn word(self) -> &'static str {
        match self {
            GroupSkip::NotMode1 => "flag mode not 1",
            GroupSkip::NodeMissing => "node missing",
            GroupSkip::NotPerWorldNode => "own save or overlay node",
            GroupSkip::NotInTree => "not per-world by the tree",
            GroupSkip::TreeUnreadable => "tree unreadable",
            GroupSkip::OutsideHeap => "outside the heap",
            GroupSkip::BufferUnreadable => "buffer unreadable",
        }
    }
}

/// Why a group is not a per-world view here (pure), None when it is: `kind` is its node's type (None: no node found),
/// `in_tree` what the per-world tree said of its buffer (None: the tree could not be read whole), `outside_heap` whether
/// an address on the way lay outside the learned heap.
pub fn skip_reason(outside_heap: bool, kind: Option<u32>, overlaid: bool, in_tree: Option<bool>) -> Option<GroupSkip> {
    let Some(kind) = kind else {
        return Some(if outside_heap { GroupSkip::OutsideHeap } else { GroupSkip::NodeMissing });
    };
    if kind != 2 || overlaid {
        return Some(GroupSkip::NotPerWorldNode);
    }
    match in_tree {
        None if outside_heap => Some(GroupSkip::OutsideHeap),
        None => Some(GroupSkip::TreeUnreadable),
        Some(false) => Some(GroupSkip::NotInTree),
        Some(true) => None,
    }
}

/// One node of the per-world tree as read: its nil byte (`+0x19`), children (`+0`, `+0x10`) and buffer (`+0x28`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreeNode {
    pub nil: bool,
    pub left: usize,
    pub right: usize,
    pub buffer: usize,
}

/// A node's read, as the caller's memory check decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeRead {
    Read(TreeNode),
    /// Over the OS budget: the work waits.
    Busy,
    /// Outside the learned flag heap: not read.
    Outside,
    /// Not readable.
    Unreadable,
}

/// Why a walk of the per-world tree gave no whole answer (kept for the key with `mirror_cheap_reads`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeFail {
    Busy,
    Outside,
    Unreadable,
    TooBig,
}

impl TreeFail {
    /// How long the failure is kept before the tree is walked again; None: for the whole (mode switches, load).
    pub fn retry_after(self) -> Option<std::time::Duration> {
        match self {
            TreeFail::Busy => Some(TREE_BUSY_RETRY),
            TreeFail::Outside | TreeFail::Unreadable => Some(TREE_RETRY),
            TreeFail::TooBig => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            TreeFail::Busy => "over the OS budget",
            TreeFail::Outside => "a node outside the heap",
            TreeFail::Unreadable => "a node unreadable",
            TreeFail::TooBig => "too many nodes",
        }
    }
}

/// What a walk of the per-world tree gave: every buffer, or why not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeWalk {
    /// `unread`: nodes skipped unread (build 24's walk only; a strict walk stops at the first).
    Whole { buffers: std::collections::HashSet<usize>, nodes: usize, unread: usize },
    Failed(TreeFail),
}

/// Walk the per-world tree from `root` (pure; `head` is its nil head). `strict` (`mirror_cheap_reads` on): the first node
/// not read ends the walk with its reason, so a partial tree is never taken for the whole (spec 10 review: a subtree left
/// unread read as "not per-world by the tree"). Not strict (build 24): such nodes are skipped and counted, and a node
/// over the budget makes the whole walk `Busy` at its end. More than `cap` nodes: `TooBig`.
pub fn walk_tree(head: usize, root: usize, cap: usize, strict: bool, mut read: impl FnMut(usize) -> NodeRead) -> TreeWalk {
    let mut buffers = std::collections::HashSet::new();
    let mut stack = vec![root];
    let (mut nodes, mut unread, mut busy) = (0usize, 0usize, false);
    while let Some(n) = stack.pop() {
        if n == head {
            continue;
        }
        let node = match read(n) {
            NodeRead::Read(node) => node,
            other => {
                let fail = match other {
                    NodeRead::Busy => TreeFail::Busy,
                    NodeRead::Outside => TreeFail::Outside,
                    _ => TreeFail::Unreadable,
                };
                if strict {
                    return TreeWalk::Failed(fail);
                }
                busy |= fail == TreeFail::Busy;
                unread += 1;
                continue;
            }
        };
        if node.nil {
            continue;
        }
        nodes += 1;
        if nodes > cap {
            return TreeWalk::Failed(TreeFail::TooBig);
        }
        buffers.insert(node.buffer);
        stack.push(node.left);
        stack.push(node.right);
    }
    if busy {
        return TreeWalk::Failed(TreeFail::Busy);
    }
    TreeWalk::Whole { buffers, nodes, unread }
}

/// The game's group number of a map flag (`0x1405CC180`): `((((a * 10 + b) * 100 + c) * 100 + d) * 10 + digit`.
pub fn group_of(a: u32, b: u32, c: u32, d: u32, digit: u32) -> u32 {
    (((a * 10 + b) * 100 + c) * 100 + d) * 10 + digit
}

/// The thousands-digit-9 flag group of a loaded map block (`0xAABBCCDD` = `mAA_BB_CC_DD`): legacy and DLC dungeons
/// (areas 10-49 and 89-99) by area and block (m10_00 -> 10009); the overworld's small tiles `m60_x_y_00` -> 1xxyy9 and
/// the DLC's `m61_x_y_00` -> 2xxyy9 (m60_42_36_00 -> 1042369). None for the larger overworld tiles (`_01`, `_02`: the
/// flags of a place belong to its small tile), the other areas 50-88 and the test areas under 10 (their groups would
/// be global groups).
pub fn spot_group(block: u32) -> Option<u32> {
    let (area, b, c, d) = (block >> 24, (block >> 16) & 0xFF, (block >> 8) & 0xFF, block & 0xFF);
    match area {
        60 | 61 if d == 0 && b <= 99 && c <= 99 => Some(group_of(area - 59, 0, b, c, SPOT_DIGIT)),
        10..=49 | 89..=99 if b <= 99 => Some(group_of(0, 0, area, b, SPOT_DIGIT)),
        _ => None,
    }
}

/// A flag bit of a group buffer (the game's order: bit `i` is byte `i / 8`, mask `0x80 >> i % 8`).
pub fn bit(bytes: &[u8; GROUP_BYTES], i: u32) -> bool {
    let i = i as usize;
    i < GROUP_BYTES * 8 && bytes[i / 8] & (0x80u8 >> (i % 8)) != 0
}

/// The flags (index in the group, the host's value) where the host's group differs from this game's.
pub fn diff(host: &[u8; GROUP_BYTES], here: &[u8; GROUP_BYTES]) -> Vec<(u32, bool)> {
    (0..GROUP_FLAGS).filter(|i| bit(host, *i) != bit(here, *i)).map(|i| (i, bit(host, i))).collect()
}

/// The ids that are on in a group.
pub fn on_ids(group: u32, bytes: &[u8; GROUP_BYTES]) -> Vec<u32> {
    (0..GROUP_FLAGS).filter(|i| bit(bytes, *i)).map(|i| group * GROUP_FLAGS + i).collect()
}

/// Why a differing flag is not mirrored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Skip {
    /// This game's own scripts set it since the last load (a local signal such as 10009350).
    OwnScript,
    /// This guest changed it in the last [`RECENT`] (its own talk flags on their way to the host).
    Recent,
    /// An item-lot pickup or shop flag (each player's own).
    Loot,
    /// The group is not a per-world buffer here (or the flag mode is not 1): a write would reach the own save.
    NotPerWorld,
    /// A flag flag_sync keeps this guest's own (Melina's acceptance and grace talk, the main story, ending requests).
    Kept,
}

/// Whether a flag differing from the host's is written into this guest's view of the host's world (`mode`: the flag
/// manager's world mode, 1 = in another's world). The save comes first: nothing is written unless the group is a
/// per-world buffer in mode 1.
pub fn apply_ok(id: u32, own_script: bool, recent: bool, loot: bool, kept: bool, per_world: bool, mode: u32) -> Result<(), Skip> {
    if !per_world || mode != 1 {
        return Err(Skip::NotPerWorld);
    }
    // The main story (group 0) is never mirrored, whatever the group a caller asked for.
    if kept || id < GROUP_FLAGS {
        return Err(Skip::Kept);
    }
    if loot {
        return Err(Skip::Loot);
    }
    if own_script {
        return Err(Skip::OwnScript);
    }
    if recent {
        return Err(Skip::Recent);
    }
    Ok(())
}

/// Whether a group node is a per-world buffer of the flag manager (pure): type 2, pointing at a buffer the manager's
/// per-world tree (`+0x158`) holds, and not one of grace_map's own overlays (type 2 too, but holding the own save's bits).
pub fn per_world_node(kind: u32, buffer_in_world_tree: bool, overlaid: bool) -> bool {
    kind == 2 && buffer_in_world_tree && !overlaid
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

/// The host's groups as answer chunks (`KIND_MIRROR_IS` texts): two per group, `"{group}.{half}.{hex}"` (half 0: bytes
/// 0-62, half 1: bytes 63-124), each well under the protocol's 256 bytes.
pub fn encode(groups: &[(u32, [u8; GROUP_BYTES])]) -> Vec<String> {
    let mut out = Vec::new();
    for (group, bytes) in groups {
        let text = hex(bytes);
        out.push(format!("{group}.0.{}", &text[..HALF_HEX]));
        out.push(format!("{group}.1.{}", &text[HALF_HEX..]));
    }
    out
}

/// One answer chunk: (group, half, its bytes); None when malformed.
pub fn decode_chunk(chunk: &str) -> Option<(u32, u8, Vec<u8>)> {
    let mut parts = chunk.splitn(3, '.');
    let group = parts.next()?.parse::<u32>().ok()?;
    let half = parts.next()?.parse::<u8>().ok()?;
    let want = match half {
        0 => HALF_HEX,
        1 => GROUP_BYTES * 2 - HALF_HEX,
        _ => return None,
    };
    let text = parts.next()?;
    if text.len() != want {
        return None;
    }
    Some((group, half, unhex(text)?))
}

/// The two halves of a group put together (pure).
pub fn join_halves(first: &[u8], second: &[u8]) -> Option<[u8; GROUP_BYTES]> {
    if first.len() != HALF_HEX / 2 || first.len() + second.len() != GROUP_BYTES {
        return None;
    }
    let mut out = [0u8; GROUP_BYTES];
    out[..first.len()].copy_from_slice(first);
    out[first.len()..].copy_from_slice(second);
    Some(out)
}

/// A group and its two halves as they arrive.
type Halves = (u32, Option<Vec<u8>>, Option<Vec<u8>>);

/// Answer chunks back into whole groups, in the order their first half came; a group with a half missing is left out.
/// None when any chunk is malformed.
pub fn decode(chunks: &[String]) -> Option<Vec<(u32, [u8; GROUP_BYTES])>> {
    let mut halves: Vec<Halves> = Vec::new();
    for chunk in chunks {
        let (group, half, bytes) = decode_chunk(chunk)?;
        let at = match halves.iter().position(|h| h.0 == group) {
            Some(at) => at,
            None => {
                halves.push((group, None, None));
                halves.len() - 1
            }
        };
        if half == 0 {
            halves[at].1 = Some(bytes);
        } else {
            halves[at].2 = Some(bytes);
        }
    }
    Some(
        halves
            .into_iter()
            .filter_map(|(group, a, b)| Some((group, join_halves(a.as_deref()?, b.as_deref()?)?)))
            .collect(),
    )
}

/// Why a guest asks (the `KIND_MIRROR_ASK` header; the host names it in its line).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The first ask of a session (after an in-place join's blocks, or the join's load).
    Join,
    /// A load in the host's world.
    Load,
    /// A world reset (a rest, followed or its own).
    Reset,
    /// This guest's loaded blocks changed.
    Blocks,
    /// The same ask again (no answer yet).
    Again,
}

impl Why {
    pub fn code(self) -> u8 {
        match self {
            Why::Join => 1,
            Why::Load => 2,
            Why::Reset => 3,
            Why::Blocks => 4,
            Why::Again => 5,
        }
    }

    pub fn from_code(code: u8) -> Option<Why> {
        Some(match code {
            1 => Why::Join,
            2 => Why::Load,
            3 => Why::Reset,
            4 => Why::Blocks,
            5 => Why::Again,
            _ => return None,
        })
    }

    /// The host line's word: join, load, reset, or ask (blocks changed, asked again).
    pub fn word(self) -> &'static str {
        match self {
            Why::Join => "join",
            Why::Load => "load",
            Why::Reset => "reset",
            Why::Blocks | Why::Again => "ask",
        }
    }
}

/// An ask's chunks (`KIND_MIRROR_ASK` texts): `"{name}|{seq}.{part}.{parts}.{why}|{group},{group},.."`, each under
/// [`CHUNK_MAX`] bytes (a long name is cut on a character boundary). An empty group list still makes one chunk.
pub fn encode_ask(name: &str, seq: u32, why: Why, groups: &[u32]) -> Vec<String> {
    let mut name = name.to_string();
    while name.len() > 64 {
        name.pop();
    }
    let room = CHUNK_MAX - name.len() - 32;
    let mut lists: Vec<Vec<String>> = vec![Vec::new()];
    for g in groups {
        let text = g.to_string();
        let last = lists.last_mut().expect("one list");
        let used: usize = last.iter().map(|t| t.len() + 1).sum();
        if used + text.len() > room && !last.is_empty() {
            lists.push(vec![text]);
        } else {
            last.push(text);
        }
    }
    let parts = lists.len();
    lists
        .iter()
        .enumerate()
        .map(|(i, list)| format!("{name}|{seq}.{i}.{parts}.{}|{}", why.code(), list.join(",")))
        .collect()
}

/// An ask chunk read back: (name, seq, part, parts, why, groups).
pub type AskChunk<'a> = (&'a str, u32, usize, usize, Why, Vec<u32>);

/// An ask chunk read back; None when malformed.
pub fn decode_ask(chunk: &str) -> Option<AskChunk<'_>> {
    let (rest, list) = chunk.rsplit_once('|')?;
    let (name, head) = rest.rsplit_once('|')?;
    let mut h = head.split('.');
    let seq = h.next()?.parse::<u32>().ok()?;
    let part = h.next()?.parse::<usize>().ok()?;
    let parts = h.next()?.parse::<usize>().ok()?;
    let why = Why::from_code(h.next()?.parse::<u8>().ok()?)?;
    if h.next().is_some() || part >= parts {
        return None;
    }
    let groups = if list.is_empty() { Vec::new() } else { list.split(',').map(|g| g.parse::<u32>().ok()).collect::<Option<Vec<u32>>>()? };
    Some((name, seq, part, parts, why, groups))
}

/// What a guest's pending ask does now (pure).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskStep {
    /// The answer may still come.
    Wait,
    /// Ask again.
    Again,
    /// No answer after [`ASK_TRIES`] asks: say so and stop.
    GiveUp,
}

/// The step for an ask sent `tries` times, the last one `waited` ago.
pub fn ask_step(tries: u8, waited: std::time::Duration) -> AskStep {
    if waited < ANSWER_WAIT {
        AskStep::Wait
    } else if tries < ASK_TRIES {
        AskStep::Again
    } else {
        AskStep::GiveUp
    }
}

/// The batch setter's off followed by an on of the same id in the same frame (a manager's "range off, then one on"):
/// the flag did not change, so it is not a second "on" for the temporary-flag learner.
pub fn reasserted(off_from_batch: bool, on_same_frame: bool) -> bool {
    off_from_batch && on_same_frame
}

/// What a presence record names: a character (EMEVD 2004[5]) or an asset (2005[3]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Thing {
    Chr,
    Asset,
}

impl Thing {
    pub fn word(self) -> &'static str {
        match self {
            Thing::Chr => "chr",
            Thing::Asset => "asset",
        }
    }
}

/// The host's shown characters and assets as `KIND_PRESENCE` chunks: `"c{entity}:{event};a{entity}:{event};.."`, each
/// under [`CHUNK_MAX`] bytes.
pub fn encode_presence(shown: &[(Thing, u32, u32)]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for (thing, entity, event) in shown {
        let rec = format!("{}{entity}:{event}", if *thing == Thing::Chr { 'c' } else { 'a' });
        if !cur.is_empty() && cur.len() + 1 + rec.len() > CHUNK_MAX {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(';');
        }
        cur.push_str(&rec);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// A presence chunk read back; None when malformed.
pub fn decode_presence(chunk: &str) -> Option<Vec<(Thing, u32, u32)>> {
    if chunk.is_empty() {
        return Some(Vec::new());
    }
    chunk
        .split(';')
        .map(|rec| {
            let thing = match rec.chars().next()? {
                'c' => Thing::Chr,
                'a' => Thing::Asset,
                _ => return None,
            };
            let (entity, event) = rec[1..].split_once(':')?;
            Some((thing, entity.parse().ok()?, event.parse().ok()?))
        })
        .collect()
}

/// The host's shown records this game hides (its own last enable of the same character or asset in this generation
/// was "off"), at most `max`, in the host's order. A record with no enable here is not named (nothing here hid it).
pub fn hidden_here(shown: &[(Thing, u32, u32)], here: impl Fn(Thing, u32) -> Option<bool>, max: usize) -> Vec<(Thing, u32, u32)> {
    shown.iter().copied().filter(|(thing, entity, _)| here(*thing, *entity) == Some(false)).take(max).collect()
}

/// An id list for a line: at most `max` ids, then "+n more".
pub fn ids_text(ids: &[u32], max: usize) -> String {
    let shown: Vec<String> = ids.iter().take(max).map(|i| i.to_string()).collect();
    if ids.len() > max { format!("[{} +{} more]", shown.join(", "), ids.len() - max) } else { format!("[{}]", shown.join(", ")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_bits(ids: &[u32]) -> [u8; GROUP_BYTES] {
        let mut b = [0u8; GROUP_BYTES];
        for i in ids {
            b[(*i / 8) as usize] |= 0x80 >> (i % 8);
        }
        b
    }

    #[test]
    fn spot_group_of_legacy_overworld_and_dlc_blocks() {
        // Stormveil (m10_00_00_00): Gostoc's spot flag 10009514 is in group 10009.
        assert_eq!(spot_group(0x0A00_0000), Some(10009));
        assert_eq!(10_009_514 / GROUP_FLAGS, 10009);
        // Stormveil's second block, Leyndell, a catacomb (m30_04), the DLC's Belurat (m20_00).
        assert_eq!(spot_group(0x0A01_0000), Some(10019));
        assert_eq!(spot_group(0x0B05_0000), Some(11059));
        assert_eq!(spot_group(0x1E04_0000), Some(30049));
        assert_eq!(spot_group(0x1400_0000), Some(20009));
        // The overworld's small tiles: m60_42_36_00 -> 1042369 (10-digit ids 1042369xxx), m60_41_38_00 (the build 23
        // guest's block 0x3c292600) -> 1041389.
        assert_eq!(spot_group(0x3C2A_2400), Some(1_042_369));
        assert_eq!(spot_group(0x3C29_2600), Some(1_041_389));
        assert_eq!(1_042_369_514u32 / GROUP_FLAGS, 1_042_369);
        // The DLC's overworld (m61_46_45_00) -> 2046459.
        assert_eq!(spot_group(0x3D2E_2D00), Some(2_046_459));
        // The larger tiles of the same build 23 log (m60_10_09_02, m60_20_19_01), other areas, the test areas.
        assert_eq!(spot_group(0x3C0A_0902), None);
        assert_eq!(spot_group(0x3C14_1301), None);
        assert_eq!(spot_group(0x3200_0000), None);
        assert_eq!(spot_group(0x0000_0000), None);
        assert_eq!(spot_group(0x0900_0000), None);
        // The game's own formula.
        assert_eq!(group_of(1, 0, 42, 36, 9), 1_042_369);
        assert_eq!(group_of(0, 0, 10, 0, 9), 10009);
    }

    #[test]
    fn diff_only_changed_bits() {
        let host = with_bits(&[514, 0, 999]);
        let here = with_bits(&[0, 350]);
        assert_eq!(diff(&host, &here), vec![(350, false), (514, true), (999, true)]);
        assert!(diff(&host, &host).is_empty());
        // Bits past 999 (the last byte's spare bits) are never flags.
        let mut spare = here;
        spare[GROUP_BYTES - 1] |= 0x00;
        assert_eq!(diff(&spare, &here), vec![]);
        assert!(bit(&host, 514) && !bit(&here, 514) && !bit(&host, 1000));
        assert_eq!(on_ids(10009, &host), vec![10_009_000, 10_009_514, 10_009_999]);
    }

    #[test]
    fn never_mirrored_table() {
        let id = 10_009_514;
        assert_eq!(apply_ok(id, false, false, false, false, true, 1), Ok(()));
        // The save first: not a per-world node, or not in flag mode 1.
        assert_eq!(apply_ok(id, false, false, false, false, false, 1), Err(Skip::NotPerWorld));
        assert_eq!(apply_ok(id, false, false, false, false, true, 0), Err(Skip::NotPerWorld));
        assert_eq!(apply_ok(id, true, true, true, true, false, 1), Err(Skip::NotPerWorld));
        // Then kept (and group 0, the main story), loot, own script, recent.
        assert_eq!(apply_ok(4680, false, false, false, true, true, 1), Err(Skip::Kept));
        assert_eq!(apply_ok(111, false, false, false, false, true, 1), Err(Skip::Kept));
        assert_eq!(apply_ok(id, true, true, true, false, true, 1), Err(Skip::Loot));
        assert_eq!(apply_ok(10_009_350, true, true, false, false, true, 1), Err(Skip::OwnScript));
        assert_eq!(apply_ok(3269, false, true, false, false, true, 1), Err(Skip::Recent));
        // A node is per-world only as the manager's own type-2 buffer, never grace_map's overlay.
        assert!(per_world_node(2, true, false));
        assert!(!per_world_node(1, true, false));
        assert!(!per_world_node(2, false, false));
        assert!(!per_world_node(2, true, true));
    }

    #[test]
    fn encode_decode_round_trip() {
        let a = with_bits(&[514, 7]);
        let b = with_bits(&[269, 999, 500]);
        let chunks = encode(&[(10009, a), (3, b)]);
        assert_eq!(chunks.len(), 4);
        assert!(chunks.iter().all(|c| c.len() <= CHUNK_MAX));
        assert_eq!(decode(&chunks), Some(vec![(10009, a), (3, b)]));
        // A half missing leaves its group out; a malformed chunk spoils the lot.
        assert_eq!(decode(&chunks[..3]), Some(vec![(10009, a)]));
        let mut bad = chunks.clone();
        bad[1] = "10009.1.zz".to_string();
        assert_eq!(decode(&bad), None);
        assert_eq!(decode_chunk("10009.2.00"), None);
        assert_eq!(decode_chunk(&chunks[0]).map(|c| (c.0, c.1, c.2.len())), Some((10009, 0, 63)));
        // The ask: a name with a bar, many groups split into chunks under the cap.
        let groups: Vec<u32> = (0..60).map(|i| 1_042_369 + i * 10).collect();
        let asks = encode_ask("Tar|nished", 7, Why::Load, &groups);
        assert!(asks.len() > 1 && asks.iter().all(|c| c.len() <= CHUNK_MAX));
        let mut back = Vec::new();
        for (i, chunk) in asks.iter().enumerate() {
            let (name, seq, part, parts, why, list) = decode_ask(chunk).expect("ask chunk");
            assert_eq!((name, seq, part, parts, why), ("Tar|nished", 7, i, asks.len(), Why::Load));
            back.extend(list);
        }
        assert_eq!(back, groups);
        assert_eq!(decode_ask(&encode_ask("x", 1, Why::Join, &[])[0]).map(|a| a.5), Some(vec![]));
        assert_eq!(decode_ask("x|1.0.1.9|3"), None);
        assert_eq!(decode_ask("x|1.1.1.1|3"), None);
        assert_eq!(Why::from_code(Why::Blocks.code()), Some(Why::Blocks));
        assert_eq!(Why::Again.word(), "ask");
        // Presence records.
        let shown: Vec<(Thing, u32, u32)> = (0..30).map(|i| (if i % 2 == 0 { Thing::Chr } else { Thing::Asset }, 10_000_700 + i, 10_003_700)).collect();
        let chunks = encode_presence(&shown);
        assert!(chunks.len() > 1 && chunks.iter().all(|c| c.len() <= CHUNK_MAX));
        let back: Vec<(Thing, u32, u32)> = chunks.iter().flat_map(|c| decode_presence(c).expect("presence chunk")).collect();
        assert_eq!(back, shown);
        assert_eq!(decode_presence("x1:2"), None);
        assert_eq!(decode_presence(""), Some(vec![]));
    }

    #[test]
    fn reasserted_is_not_a_second_on() {
        // H 02:12:43: 10009514 off from the batch setter's return site, then on, in one frame.
        assert!(reasserted(true, true));
        assert!(!reasserted(true, false));
        assert!(!reasserted(false, true));
        assert!(!reasserted(false, false));
    }

    #[test]
    fn an_unanswered_ask_is_sent_three_times() {
        use std::time::Duration;
        assert_eq!(ask_step(1, Duration::from_secs(1)), AskStep::Wait);
        assert_eq!(ask_step(1, ANSWER_WAIT), AskStep::Again);
        assert_eq!(ask_step(2, Duration::from_secs(4)), AskStep::Again);
        assert_eq!(ask_step(3, Duration::from_secs(2)), AskStep::Wait);
        assert_eq!(ask_step(3, ANSWER_WAIT), AskStep::GiveUp);
    }

    /// Spec 2026-12-08/10 decision 1: with `mirror_cheap_reads` nothing outside the learned heap is read; a run the OS
    /// reports again from a lower page widens the kept range; at most HEAP_RANGES_MAX ranges.
    #[test]
    fn an_address_outside_the_learned_heap_is_not_read() {
        let mut ranges = Vec::new();
        assert!(!in_ranges(&ranges, 0x7ff4_6066_fc00, GROUP_BYTES));
        assert!(learn_range(&mut ranges, 0x7ff4_334b_a000, 0x7ff4_92bc_0000));
        assert!(in_ranges(&ranges, 0x7ff4_6066_fc00, GROUP_BYTES));
        assert!(in_ranges(&ranges, 0x7ff4_92bc_0000 - 0x30, 0x30));
        assert!(!in_ranges(&ranges, 0x7ff4_92bc_0000 - 0x10, 0x30));
        assert!(!in_ranges(&ranges, 0x7ff4_334b_9f00, 0x30));
        assert!(!in_ranges(&ranges, 0x1000, 8));
        assert!(!in_ranges(&ranges, usize::MAX - 4, 8));
        // The same run asked from a lower page: one range, from the lower start.
        assert!(learn_range(&mut ranges, 0x7ff4_334b_9000, 0x7ff4_92bc_0000));
        assert_eq!(ranges, vec![(0x7ff4_334b_9000, 0x7ff4_92bc_0000)]);
        assert!(in_ranges(&ranges, 0x7ff4_334b_9f00, 0x30));
        // Other runs up to the cap, then nothing more is kept.
        for i in 1..HEAP_RANGES_MAX {
            assert!(learn_range(&mut ranges, 0x1000_0000 * i, 0x1000_0000 * i + 0x1000));
        }
        assert!(!learn_range(&mut ranges, 0x9000_0000, 0x9000_1000));
        assert!(!learn_range(&mut ranges, 0x9000_1000, 0x9000_1000));
        assert_eq!(ranges.len(), HEAP_RANGES_MAX);
    }

    /// Decision 2: the key is (mode switches, load); a world reset (draw_watch's generation) keeps the answers.
    #[test]
    fn the_cache_key_ignores_the_draw_generation() {
        assert_eq!(cache_key(3, 7, 1, true), cache_key(3, 7, 9, true));
        assert_ne!(cache_key(3, 7, 1, true), cache_key(4, 7, 1, true));
        assert_ne!(cache_key(3, 7, 1, true), cache_key(3, 8, 1, true));
        // Switch off: build 24's key with the generation.
        assert_ne!(cache_key(3, 7, 1, false), cache_key(3, 7, 9, false));
    }

    /// Decision 3: the host re-reads every 5 s, sooner after a load (never within 0.5 s).
    #[test]
    fn the_host_rereads_at_most_every_5_s() {
        use std::time::Duration;
        assert!(host_reread_due(None, false));
        assert!(!host_reread_due(Some(Duration::from_millis(500)), false));
        assert!(!host_reread_due(Some(Duration::from_millis(4999)), false));
        assert!(host_reread_due(Some(HOST_REREAD_EVERY), false));
        assert!(!host_reread_due(Some(Duration::from_millis(100)), true));
        assert!(host_reread_due(Some(PUSH_EVERY), true));
    }

    /// Decision 4: each skip names one reason, and the reasons read apart.
    #[test]
    fn skip_reasons_are_distinct() {
        use std::collections::HashSet;
        let all = [
            GroupSkip::NotMode1,
            GroupSkip::NodeMissing,
            GroupSkip::NotPerWorldNode,
            GroupSkip::NotInTree,
            GroupSkip::TreeUnreadable,
            GroupSkip::OutsideHeap,
            GroupSkip::BufferUnreadable,
        ];
        let words: HashSet<&str> = all.iter().map(|s| s.word()).collect();
        assert_eq!(words.len(), all.len());
        assert_ne!(GroupSkip::BufferUnreadable.word(), GroupSkip::OutsideHeap.word());
        assert_eq!(skip_reason(false, None, false, None), Some(GroupSkip::NodeMissing));
        assert_eq!(skip_reason(true, None, false, None), Some(GroupSkip::OutsideHeap));
        assert_eq!(skip_reason(false, Some(1), false, Some(true)), Some(GroupSkip::NotPerWorldNode));
        assert_eq!(skip_reason(false, Some(2), true, Some(true)), Some(GroupSkip::NotPerWorldNode));
        assert_eq!(skip_reason(false, Some(2), false, None), Some(GroupSkip::TreeUnreadable));
        assert_eq!(skip_reason(true, Some(2), false, None), Some(GroupSkip::OutsideHeap));
        assert_eq!(skip_reason(false, Some(2), false, Some(false)), Some(GroupSkip::NotInTree));
        assert_eq!(skip_reason(true, Some(2), false, Some(true)), None);
        // Build 24's cap was under the 10,000 keys the game itself looks up in the tree.
        const { assert!(WORLD_TREE_MAX > 10_000 + 140) };
        const { assert!(WORLD_TREE_MAX_OLD == 8192) };
    }

    /// A small tree in a map: node -> (left, right, buffer); 1 is the nil head.
    fn tree_read(nodes: &[(usize, usize, usize, usize)], bad: &[(usize, NodeRead)]) -> impl FnMut(usize) -> NodeRead {
        let nodes = nodes.to_vec();
        let bad = bad.to_vec();
        move |n| {
            if let Some((_, r)) = bad.iter().find(|(a, _)| *a == n) {
                return *r;
            }
            nodes
                .iter()
                .find(|x| x.0 == n)
                .map_or(NodeRead::Unreadable, |&(_, left, right, buffer)| NodeRead::Read(TreeNode { nil: false, left, right, buffer }))
        }
    }

    /// Spec 10 review: with `mirror_cheap_reads` a tree with a node outside the heap (or over the budget, or unreadable)
    /// is not taken for the whole tree; build 24's walk skips it; more than the cap is too big.
    #[test]
    fn a_partial_tree_is_never_kept_whole() {
        // root 10 -> 20, 30; 30 -> 40 (buffer 0xd00), the rest leaves pointing at the head 1.
        let t = [(10, 20, 30, 0xa00), (20, 1, 1, 0xb00), (30, 40, 1, 0xc00), (40, 1, 1, 0xd00)];
        match walk_tree(1, 10, WORLD_TREE_MAX, true, tree_read(&t, &[])) {
            TreeWalk::Whole { buffers, nodes, unread } => {
                assert_eq!(nodes, 4);
                assert_eq!(unread, 0);
                assert!(buffers.contains(&0xd00) && buffers.len() == 4);
            }
            other => panic!("{other:?}"),
        }
        for (r, fail) in [(NodeRead::Outside, TreeFail::Outside), (NodeRead::Busy, TreeFail::Busy), (NodeRead::Unreadable, TreeFail::Unreadable)] {
            assert_eq!(walk_tree(1, 10, WORLD_TREE_MAX, true, tree_read(&t, &[(30, r)])), TreeWalk::Failed(fail));
        }
        // Build 24 (not strict): the subtree under 30 is skipped and the rest kept; a busy node fails the whole walk.
        match walk_tree(1, 10, WORLD_TREE_MAX_OLD, false, tree_read(&t, &[(30, NodeRead::Outside)])) {
            TreeWalk::Whole { buffers, nodes, unread } => {
                assert_eq!((nodes, unread), (2, 1));
                assert!(!buffers.contains(&0xd00));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(walk_tree(1, 10, WORLD_TREE_MAX_OLD, false, tree_read(&t, &[(20, NodeRead::Busy)])), TreeWalk::Failed(TreeFail::Busy));
        assert_eq!(walk_tree(1, 10, 3, true, tree_read(&t, &[])), TreeWalk::Failed(TreeFail::TooBig));
        // A nil node is not counted and ends its branch.
        let nil = |n: usize| if n == 20 { NodeRead::Read(TreeNode { nil: true, left: 99, right: 99, buffer: 0 }) } else { tree_read(&t, &[])(n) };
        assert!(matches!(walk_tree(1, 10, WORLD_TREE_MAX, true, nil), TreeWalk::Whole { nodes: 3, .. }));
        // How long each failure is kept.
        assert_eq!(TreeFail::Busy.retry_after(), Some(TREE_BUSY_RETRY));
        assert_eq!(TreeFail::Outside.retry_after(), Some(TREE_RETRY));
        assert_eq!(TreeFail::Unreadable.retry_after(), Some(TREE_RETRY));
        assert_eq!(TreeFail::TooBig.retry_after(), None);
    }

    #[test]
    fn only_what_this_game_hid_is_named() {
        let shown = vec![(Thing::Chr, 10_000_700, 10_003_700), (Thing::Asset, 10_001_700, 10_003_700), (Thing::Chr, 10_000_706, 10_003_706)];
        let here = |thing: Thing, entity: u32| match (thing, entity) {
            (Thing::Chr, 10_000_700) => Some(false),
            (Thing::Asset, 10_001_700) => Some(false),
            (Thing::Chr, 10_000_706) => Some(true),
            _ => None,
        };
        assert_eq!(hidden_here(&shown, here, 20), shown[..2].to_vec());
        assert_eq!(hidden_here(&shown, here, 1), shown[..1].to_vec());
        assert_eq!(hidden_here(&shown, |_, _| None, 20), vec![]);
        assert_eq!(ids_text(&[1, 2, 3], 2), "[1, 2 +1 more]");
        assert_eq!(ids_text(&[1, 2], 2), "[1, 2]");
    }
}
