//! NPC quest steps shared whole (docs/NPC-STEPS-AND-HANDINS-PLAN.md Part 1, 2026-12-03, live switch `npc_steps`).
//!
//! A step is "a group of flags turned off, then one flag of it turned on": the event scripts do it with their batch
//! setter (EMEVD 2003[22] / 2003[63], recognised by their two call sites into the setter, byte-checked), talk scripts
//! and map events one flag at a time in one frame. A step is sent as ONE message {group, the flags that were on, the
//! flag now on} instead of separate flags, and applied whole:
//! - NPC blocks 3100-4999: only where that game is at the step the sender left (owner's rule 3, "same step"); a guest
//!   reads its own world's step with the game's home-world getter, so the host's copy in the session cannot fool it;
//! - other groups (map flags: where an NPC stands, what it says): the group is cleared the way the script cleared it
//!   (only the flags that are on), then the new flag is set (before, only "on" travelled: an NPC could stand in two
//!   places);
//! - never half: if this game's own scripts changed any flag of the step in the last 90 s, it is not applied here.
//!
//! A guest's own world gets the step too, offs included, at the same moment (home-world setter, as for world changes).
//! Offs are held for up to two frames so their "on" can claim them; offs that no step claims are shared as before.

use super::*;

/// `Progress` kind: an NPC step (`id` = the flag turned on, `who` = "name|mode|lo|hi|old,old,...").
pub(super) const KIND_STEP: u8 = 14;

/// The batch setter's calls into the setter `0x1405D3410` (static, 2.7.2.0): EMEVD 2003[22] (plain: counter edi, last
/// id r12d, `inc edi; cmp edi,r12d; jbe`) and 2003[63] (networked: counter ebx, last id r13d, `cmp ebx,r13d` at
/// `0x14056D41E`). Return rvas and the bytes checked after them.
const RET_BATCH_PLAIN: usize = 0x56_D339;
const RET_BATCH_NET: usize = 0x56_D3FC;
const PLAIN_AFTER: [u8; 7] = [0xFF, 0xC7, 0x41, 0x3B, 0xFC, 0x76, 0x80];
const NET_AFTER: [u8; 5] = [0x8B, 0xC3, 0x83, 0xFB, 0xFF];
const NET_LOOP: (usize, [u8; 5]) = (0x56_D41C, [0xFF, 0xC3, 0x41, 0x3B, 0xDD]);

/// The widest group taken as a step (the widest known one is 15 flags).
const MAX_WIDTH: u32 = 40;
/// The most flags one step clears.
const MAX_OLD: usize = 64;

/// The exclusive groups ("batch off, then one on") of the base game's common event scripts (a script over a public
/// decompile turned them into numbers; no script text): 93 NPC-block groups, the 4700-4813 subgroups, one 8-digit
/// group. More are learned while playing (`npc-groups.txt`).
const KNOWN_GROUPS: [(u32, u32); 117] = [
    (3100, 3104), (3105, 3119), (3160, 3164), (3165, 3178), (3180, 3184), (3185, 3199), (3220, 3224), (3225, 3228),
    (3260, 3264), (3265, 3269), (3265, 3270), (3280, 3284), (3285, 3298), (3360, 3364), (3365, 3377), (3380, 3383),
    (3385, 3397), (3400, 3403), (3405, 3417), (3420, 3424), (3425, 3439), (3440, 3444), (3445, 3457), (3460, 3463),
    (3465, 3469), (3480, 3484), (3485, 3499), (3540, 3544), (3545, 3559), (3560, 3563), (3565, 3577), (3580, 3583),
    (3585, 3587), (3600, 3603), (3605, 3617), (3620, 3624), (3625, 3639), (3625, 3637), (3640, 3643), (3645, 3657),
    (3660, 3663), (3665, 3671), (3680, 3684), (3685, 3699), (3700, 3704), (3705, 3719), (3720, 3724), (3725, 3739),
    (3740, 3743), (3745, 3757), (3760, 3763), (3765, 3777), (3780, 3783), (3785, 3787), (3800, 3803), (3805, 3806),
    (3820, 3823), (3825, 3829), (3840, 3844), (3845, 3859), (3860, 3864), (3865, 3879), (3880, 3884), (3885, 3899),
    (3900, 3903), (3905, 3917), (3940, 3944), (3945, 3949), (3960, 3963), (3965, 3968), (4040, 4043), (4045, 4057),
    (4060, 4063), (4065, 4077), (4100, 4104), (4105, 4119), (4120, 4123), (4125, 4137), (4140, 4144), (4145, 4159),
    (4160, 4163), (4165, 4177), (4180, 4183), (4185, 4197), (4200, 4203), (4205, 4217), (4220, 4223), (4225, 4237),
    (4240, 4243), (4245, 4257), (4700, 4704), (4705, 4719), (4720, 4723), (4725, 4728), (4730, 4733), (4735, 4738),
    (4740, 4743), (4740, 4744), (4745, 4748), (4745, 4758), (4750, 4753), (4755, 4758), (4760, 4763), (4765, 4768),
    (4770, 4773), (4775, 4778), (4780, 4783), (4785, 4788), (4790, 4793), (4795, 4798), (4800, 4803), (4805, 4808),
    (4810, 4813), (4960, 4964), (4965, 4979), (4980, 4984), (10009510, 10009514),
];

/// The quest NPCs' blocks: the same-step rule holds here.
fn npc_flag(id: u32) -> bool {
    (3_100..5_000).contains(&id)
}

static BATCH_OK: AtomicBool = AtomicBool::new(false);
/// Frames (flag_sync ticks) since start.
static FRAME: AtomicU32 = AtomicU32::new(0);
static STEP_LOGS: AtomicU32 = AtomicU32::new(0);
const STEP_LOG_MAX: u32 = 400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Step {
    /// `b`: the range a batch cleared; `k`: a known group (checked; only `old` is cleared); `x`: just `old`.
    mode: u8,
    lo: u32,
    hi: u32,
    /// The flags that were on (sorted).
    old: Vec<u32>,
    new: u32,
}

impl Step {
    fn ranged(&self) -> bool {
        self.mode != b'x'
    }

    fn ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.old.iter().copied().chain(std::iter::once(self.new))
    }

    fn encode(&self, name: &str) -> String {
        let old: Vec<String> = self.old.iter().map(u32::to_string).collect();
        format!("{name}|{}|{}|{}|{}", self.mode as char, self.lo, self.hi, old.join(","))
    }

    fn decode(who: &str, new: u32) -> Option<(String, Step)> {
        let mut parts = who.rsplitn(5, '|');
        let old = parts.next()?;
        let hi = parts.next()?.parse().ok()?;
        let lo = parts.next()?.parse().ok()?;
        let mode = match parts.next()? {
            "b" => b'b',
            "k" => b'k',
            "x" => b'x',
            _ => return None,
        };
        let name = parts.next()?.to_string();
        let old = if old.is_empty() { Vec::new() } else { old.split(',').map(|v| v.parse().ok()).collect::<Option<Vec<u32>>>()? };
        Some((name, Step { mode, lo, hi, old, new }))
    }

    fn sane(&self) -> bool {
        let inside = |id: u32| self.lo <= id && id <= self.hi;
        self.new != 0
            && self.old.len() <= MAX_OLD
            && !self.old.contains(&self.new)
            && !self.old.contains(&0)
            && (!self.ranged() || (inside(self.new) && self.hi - self.lo <= MAX_WIDTH && self.old.iter().all(|&i| inside(i))))
            && (self.ranged() || !self.old.is_empty())
    }

    fn npc(&self) -> bool {
        npc_flag(self.new)
    }

    fn describe(&self) -> String {
        let group = if self.ranged() { format!("{}-{}", self.lo, self.hi) } else { "flags".to_string() };
        format!("{group}: {:?} -> {}", self.old, self.new)
    }
}

/// Where a game stands against a step.
#[derive(Debug, PartialEq, Eq)]
enum Judge {
    /// At the step the sender left: apply it.
    Same,
    /// Already at the new step.
    Already,
    /// At another step.
    Different,
    /// A flag could not be read.
    Unread,
}

fn judge(step: &Step, read: impl Fn(u32) -> Option<bool>) -> Judge {
    let Some(new_on) = read(step.new) else {
        return Judge::Unread;
    };
    if step.ranged() {
        let mut on = Vec::new();
        for id in step.lo..=step.hi {
            if id == step.new {
                continue;
            }
            match read(id) {
                Some(true) => on.push(id),
                Some(false) => {}
                None => return Judge::Unread,
            }
        }
        if new_on && on.is_empty() {
            Judge::Already
        } else if !new_on && on == step.old {
            Judge::Same
        } else {
            Judge::Different
        }
    } else {
        let (mut all_on, mut all_off) = (true, true);
        for &id in &step.old {
            match read(id) {
                Some(v) => {
                    all_on &= v;
                    all_off &= !v;
                }
                None => return Judge::Unread,
            }
        }
        if new_on && all_off {
            Judge::Already
        } else if !new_on && all_on {
            Judge::Same
        } else {
            Judge::Different
        }
    }
}

/// Clear the step's group the way the script did (only flags that are on), then set the new flag. Returns the flags
/// written.
fn write(step: &Step, read: impl Fn(u32) -> Option<bool>, set: impl Fn(u32, bool) -> bool) -> usize {
    let clear: Vec<u32> = if step.mode == b'b' {
        (step.lo..=step.hi).filter(|&i| i != step.new && read(i) == Some(true)).collect()
    } else {
        step.old.iter().copied().filter(|&i| read(i) == Some(true)).collect()
    };
    let mut n = 0;
    for id in clear {
        n += usize::from(set(id, false));
    }
    if read(step.new) != Some(true) {
        n += usize::from(set(step.new, true));
    }
    n
}

/// Which offs may belong together without a batch: one NPC's block (20 flags), or 100 flags of a map block or story
/// range.
fn group_key(id: u32) -> u64 {
    if npc_flag(id) { (1u64 << 32) | u64::from(id / 20) } else { (2u64 << 32) | u64::from(id / 100) }
}

/// The smallest group containing `id` among `groups`.
fn smallest(groups: impl Iterator<Item = (u32, u32)>, id: u32) -> Option<(u32, u32)> {
    groups.filter(|&(lo, hi)| lo <= id && id <= hi).min_by_key(|&(lo, hi)| hi - lo)
}

/// Form the step a flag turning on makes with the offs held this frame and the last (`offs`: id and the batch range it
/// came from) and the batch ranges seen then. Returns the step (None: a lone flag, shared as before) and which offs it
/// takes (an off of the new flag itself is always taken: it was set again).
fn form(
    new: u32,
    ranges: &[(u32, u32)],
    offs: &[(u32, Option<(u32, u32)>)],
    known: impl Fn(u32) -> Option<(u32, u32)>,
    on_now: impl Fn(u32) -> Option<bool>,
) -> (Option<Step>, Vec<usize>) {
    let inside = |(lo, hi): (u32, u32), id: u32| lo <= id && id <= hi;
    let mut taken: Vec<usize> = offs.iter().enumerate().filter(|(_, o)| o.0 == new).map(|(i, _)| i).collect();
    let sorted = |mut v: Vec<u32>| {
        v.sort_unstable();
        v.dedup();
        v
    };
    if let Some(range) = smallest(ranges.iter().copied(), new) {
        let mine: Vec<usize> = offs.iter().enumerate().filter(|(_, o)| o.0 != new && inside(range, o.0)).map(|(i, _)| i).collect();
        let old = sorted(mine.iter().map(|&i| offs[i].0).collect());
        taken.extend(mine);
        return (Some(Step { mode: b'b', lo: range.0, hi: range.1, old, new }), taken);
    }
    let key = group_key(new);
    let mine: Vec<usize> =
        offs.iter().enumerate().filter(|(_, o)| o.0 != new && o.1.is_none() && group_key(o.0) == key).map(|(i, _)| i).collect();
    let old = sorted(mine.iter().map(|&i| offs[i].0).collect());
    taken.extend(mine);
    let group = known(new);
    if old.is_empty() {
        // A lone flag of a known NPC group with nothing else of the group on: the step from "none" (the other game
        // must have none on either, or it would end with two).
        let step = group.filter(|_| npc_flag(new)).and_then(|(lo, hi)| {
            let others_off = (lo..=hi).filter(|&i| i != new).all(|i| on_now(i) == Some(false));
            others_off.then(|| Step { mode: b'k', lo, hi, old: Vec::new(), new })
        });
        return (step, taken);
    }
    let step = match group {
        Some((lo, hi)) if old.iter().all(|&i| inside((lo, hi), i)) => Step { mode: b'k', lo, hi, old, new },
        _ => Step { mode: b'x', lo: 0, hi: 0, old, new },
    };
    (Some(step), taken)
}

struct Run {
    ret: usize,
    lo: u32,
    hi: u32,
    next: u32,
    frame: u32,
}

struct Off {
    id: u32,
    frame: u32,
    range: Option<(u32, u32)>,
    /// Shared as a story flag's off when no step takes it.
    story: bool,
    /// Written into this guest's own world then.
    home: bool,
}

#[derive(Default)]
struct Buf {
    run: Option<Run>,
    ranges: Vec<(u32, u32, u32)>,
    offs: Vec<Off>,
    /// Steps to send at the frame's end, and whether a guest's own world takes them.
    out: Vec<(Step, bool)>,
    /// Map-block steps waiting for their flag to settle (flag_sync's `WORLD_SETTLE`).
    settling: HashMap<u32, (Step, std::time::Instant)>,
    learned: Option<HashSet<(u32, u32)>>,
}

static BUF: Mutex<Option<Buf>> = Mutex::new(None);

fn with_buf<R>(f: impl FnOnce(&mut Buf) -> R) -> Option<R> {
    let mut guard = BUF.lock().ok()?;
    Some(f(guard.get_or_insert_with(Buf::default)))
}

fn live() -> bool {
    crate::solo_rules::live_npc_steps()
}

fn groups_file() -> Option<std::path::PathBuf> {
    Some(crate::logger::active_log_dir()?.parent()?.join("npc-groups.txt"))
}

fn learned(b: &mut Buf) -> &mut HashSet<(u32, u32)> {
    b.learned.get_or_insert_with(|| {
        let text = groups_file().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        text.lines()
            .filter_map(|l| {
                let (lo, hi) = l.trim().split_once('-')?;
                Some((lo.parse().ok()?, hi.parse().ok()?))
            })
            .filter(|&(lo, hi): &(u32, u32)| lo <= hi && hi - lo <= MAX_WIDTH)
            .collect()
    })
}

/// A batch's group seen live: kept for the next sessions.
fn learn(b: &mut Buf, lo: u32, hi: u32) {
    if KNOWN_GROUPS.contains(&(lo, hi)) || !learned(b).insert((lo, hi)) {
        return;
    }
    log::info!("flag_sync: learned the flag group {lo}-{hi} (a script's step)");
    if let Some(path) = groups_file() {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{lo}-{hi}");
        }
    }
}

/// Byte-check the batch call sites (install, after the setter hook).
pub(super) fn install(base: usize) {
    let set = base + SET_FLAG_OFFSET;
    let calls = |ret: usize| {
        let site = base + ret - 5;
        peek::<u8>(site) == 0xE8 && (base + ret).wrapping_add_signed(peek::<i32>(site + 1) as isize) == set
    };
    let ok = calls(RET_BATCH_PLAIN)
        && code_reads(base + RET_BATCH_PLAIN, &PLAIN_AFTER)
        && calls(RET_BATCH_NET)
        && code_reads(base + RET_BATCH_NET, &NET_AFTER)
        && code_reads(base + NET_LOOP.0, &NET_LOOP.1);
    BATCH_OK.store(ok, Ordering::Relaxed);
    if ok {
        log::info!("flag_sync: the event scripts' batch setter calls read as expected — NPC steps are caught whole");
    } else {
        log::warn!("flag_sync: the batch setter calls moved; NPC steps only from flags set one at a time");
    }
}

/// Every setter call (before the original; not our own writes): a batch turning a range off starts or continues a run.
pub(super) fn see_call(r: &Registers) {
    if !BATCH_OK.load(Ordering::Relaxed) || r.r8 as u8 != 0 || r.rsp == 0 {
        return;
    }
    let base = BASE.load(Ordering::Relaxed);
    let ret = peek::<usize>(r.rsp as usize).wrapping_sub(base);
    let hi = match ret {
        RET_BATCH_PLAIN => r.r12 as u32,
        RET_BATCH_NET => r.r13 as u32,
        _ => return,
    };
    if !live() {
        return;
    }
    let id = peek::<u32>(r.rdx as usize);
    let frame = FRAME.load(Ordering::Relaxed);
    let _ = with_buf(|b| {
        if let Some(run) = b.run.as_mut()
            && run.ret == ret
            && run.hi == hi
            && run.next == id
            && run.frame == frame
        {
            run.next = id.wrapping_add(1);
            return;
        }
        if hi >= id && hi - id <= MAX_WIDTH && id != 0 {
            b.run = Some(Run { ret, lo: id, hi, next: id.wrapping_add(1), frame });
            b.ranges.push((id, hi, frame));
        } else {
            b.run = None;
        }
    });
}

/// A shareable flag turned off (after_set): held for the frame and the next so a step's "on" can take it. Returns
/// false when steps are off (the caller shares it as before).
pub(super) fn hold_off(id: u32, ret: usize, story: bool, home: bool) -> bool {
    if !live() {
        return false;
    }
    let frame = FRAME.load(Ordering::Relaxed);
    with_buf(|b| {
        let range = match &b.run {
            Some(run) if run.ret == ret && run.lo <= id && id <= run.hi => Some((run.lo, run.hi)),
            _ => None,
        };
        b.offs.push(Off { id, frame, range, story, home });
    })
    .is_some()
}

/// This module's frame count (bumped by [`tick`]): "the same frame" for flag_sync's re-assert test (docs/plans/
/// 2026-12-07c/08-world-mirror-npcs.md decision 5).
pub(super) fn frame() -> u32 {
    FRAME.load(Ordering::Relaxed)
}

/// An on that only re-asserted `id` (the batch setter's off of the same id in this frame, flag_sync's `note_on`):
/// nothing changed, so the held off of `id` is dropped, not shared.
pub(super) fn drop_off(id: u32) {
    let _ = with_buf(|b| b.offs.retain(|o| o.id != id));
}

/// A shareable flag turned on (after_set). A story flag: true when it made a step (sent at the frame's end instead of
/// the flag). A map-block flag (`map`): its step waits with it for the settle.
pub(super) fn step_on(new: u32, map: bool, home: bool) -> bool {
    if !live() {
        return false;
    }
    let frame = FRAME.load(Ordering::Relaxed);
    with_buf(|b| {
        let ranges: Vec<(u32, u32)> = b.ranges.iter().filter(|r| frame.wrapping_sub(r.2) <= 1).map(|r| (r.0, r.1)).collect();
        let offs: Vec<(u32, Option<(u32, u32)>)> = b.offs.iter().map(|o| (o.id, o.range)).collect();
        let known: Vec<(u32, u32)> = KNOWN_GROUPS.iter().copied().chain(learned(b).iter().copied()).collect();
        let (step, taken) = form(new, &ranges, &offs, |id| smallest(known.iter().copied(), id), flag_value);
        let mut i = 0;
        b.offs.retain(|_| {
            let keep = !taken.contains(&i);
            i += 1;
            keep
        });
        let Some(step) = step else {
            return false;
        };
        if step.mode == b'b' {
            learn(b, step.lo, step.hi);
        }
        if map {
            b.settling.insert(new, (step, std::time::Instant::now()));
        } else {
            b.out.push((step, home));
        }
        true
    })
    .unwrap_or(false)
}

/// A map-block flag that settled: its step, if it made one.
pub(super) fn settled(id: u32) -> Option<Step> {
    with_buf(|b| b.settling.remove(&id).map(|(s, _)| s)).flatten()
}

/// The session is over: every map-block step still waiting to settle is dropped (flag_sync names them in its log;
/// nothing younger than the settle time is carried). Each flag with its age.
pub(super) fn drop_settling() -> Vec<(u32, std::time::Duration)> {
    with_buf(|b| std::mem::take(&mut b.settling).into_iter().map(|(id, (_, t))| (id, t.elapsed())).collect()).unwrap_or_default()
}

/// Send a settled map-block step: offs turned on again since are left out; none left (and no range) = a lone flag.
pub(super) fn send_settled(mut step: Step) {
    step.old.retain(|&i| flag_value(i) == Some(false));
    if !step.ranged() && step.old.is_empty() {
        crate::progress::report(KIND_WORLD, step.new, own_name());
        if world_type() != 0 {
            home_write(step.new, true);
        }
        return;
    }
    send(&step, world_type() != 0);
}

fn send(step: &Step, home: bool) {
    if STEP_LOGS.fetch_add(1, Ordering::Relaxed) < STEP_LOG_MAX {
        log::info!("flag_sync: NPC step {} — sent whole", step.describe());
    }
    crate::progress::report(KIND_STEP, step.new, step.encode(&own_name()));
    if home {
        own_world(step, "this player");
    }
}

/// Per frame (flag_sync's tick, first): steps made this frame are sent; offs no step took within two frames are
/// shared as before.
pub(super) fn tick() {
    let frame = FRAME.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    let Some((due, out)) = with_buf(|b| {
        let (due, keep): (Vec<Off>, Vec<Off>) = std::mem::take(&mut b.offs).into_iter().partition(|o| frame.wrapping_sub(o.frame) >= 2);
        b.offs = keep;
        b.ranges.retain(|r| frame.wrapping_sub(r.2) <= 1);
        if b.run.as_ref().is_some_and(|r| frame.wrapping_sub(r.frame) >= 2) {
            b.run = None;
        }
        b.settling.retain(|_, (_, t)| t.elapsed() < std::time::Duration::from_secs(120));
        (due, std::mem::take(&mut b.out))
    }) else {
        return;
    };
    for off in due {
        if off.story {
            crate::progress::report(KIND_STORY_OFF, off.id, own_name());
            if off.home {
                home_write(off.id, false);
            }
        }
    }
    for (step, home) in out {
        send(&step, home);
    }
}

/// A step into this guest's own world: an NPC's only at the same step (its own world read with the home getter);
/// others whole.
fn own_world(step: &Step, who: &str) {
    if world_type() == 0 || !crate::solo_rules::live_world_changes() {
        return;
    }
    if step.npc() {
        match judge(step, home_value) {
            Judge::Same => {
                let n = write(step, home_value, home_write);
                log::info!("flag_sync: NPC step {} from {who} written into this character's own world ({n} flags)", step.describe());
            }
            Judge::Already => {}
            Judge::Different => {
                log::info!("flag_sync: NPC step {} from {who}: this character's own world is at a different step — left as it is", step.describe())
            }
            Judge::Unread => log::info!("flag_sync: NPC step {} from {who}: own world unreadable — left as it is", step.describe()),
        }
    } else if keep_for_own_world(step.new) {
        write(step, home_value, home_write);
    }
}

/// Another game's step (flag_sync's apply).
pub(super) fn apply(e: &crate::progress::ProgressEvent, lobby: Option<LobbyState>) {
    let Some((who, step)) = Step::decode(&e.who, e.id).filter(|(_, s)| s.sane()) else {
        log::warn!("flag_sync: an NPC step from another game did not read ({} / {})", e.id, e.who);
        return;
    };
    // A step holding a flag that is each player's own (a personal item-flag group, a per-player shop flag): a new
    // build never sends one (its story and map arms leave these flags out); this is for an older peer.
    if switch_on(Live::MapFlagsOnly)
        && step.ids().any(|id| crate::solo_feel::personal_flag(id) || with_tables(|t| t.per_player.contains(&id)).unwrap_or(false))
    {
        if STEP_LOGS.fetch_add(1, Ordering::Relaxed) < STEP_LOG_MAX {
            log::info!("flag_sync: step {} from {who} refused — a flag of it is each player's own", step.describe());
        }
        return;
    }
    if !live() {
        log::info!("flag_sync: NPC step {} from {who} not applied — live switch npc_steps is off", step.describe());
        return;
    }
    if host_refuses_story(KIND_STORY, step.new, lobby) {
        log::info!("flag_sync: NPC step {} from {who} not applied — the main story goes host -> guest only", step.describe());
        return;
    }
    if !step.npc() && step.ids().any(is_transient) {
        log::info!("flag_sync: step {} from {who} not applied — a flag of it is temporary state", step.describe());
        return;
    }
    let verbose = STEP_LOGS.fetch_add(1, Ordering::Relaxed) < STEP_LOG_MAX;
    if step.ids().any(scripts_changed_lately) {
        if verbose {
            log::info!(
                "flag_sync: NPC step {} from {who} not applied here — this game's scripts changed it in the last {} s",
                step.describe(),
                LOCAL_HOLD.as_secs()
            );
        }
    } else {
        let wrote = match judge(&step, flag_value) {
            Judge::Same => Some(write(&step, flag_value, set_flag_to)),
            Judge::Already => None,
            Judge::Different if step.npc() => {
                log::info!("flag_sync: NPC step {} from {who}: this game is at a different step — not applied", step.describe());
                None
            }
            Judge::Different => Some(write(&step, flag_value, set_flag_to)),
            Judge::Unread => None,
        };
        if let Some(n) = wrote {
            if let Ok(mut m) = LAST_APPLIED.lock() {
                m.get_or_insert_with(HashMap::new).insert(e.from, std::time::Instant::now());
            }
            if verbose {
                log::info!("flag_sync: applied step {} from {who} ({n} flags)", step.describe());
            }
        }
    }
    own_world(&step, &who);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(on: &[u32]) -> impl Fn(u32) -> Option<bool> + '_ {
        move |id| Some(on.contains(&id))
    }

    fn known(id: u32) -> Option<(u32, u32)> {
        smallest(KNOWN_GROUPS.iter().copied(), id)
    }

    #[test]
    fn a_batch_off_then_one_on_is_one_step_with_the_flag_that_was_on() {
        // Rya's phase group 3425-3439: 3426 was on; the batch cleared it, then 3427 turned on.
        let (step, taken) = form(3427, &[(3425, 3439)], &[(3426, Some((3425, 3439))), (9000, None)], known, flags(&[]));
        assert_eq!(step, Some(Step { mode: b'b', lo: 3425, hi: 3439, old: vec![3426], new: 3427 }));
        assert_eq!(taken, vec![0], "an off outside the group stays its own");
    }

    #[test]
    fn talk_offs_in_the_same_npc_block_make_a_step() {
        let (step, taken) = form(3427, &[], &[(3426, None), (3446, None)], known, flags(&[]));
        assert_eq!(step, Some(Step { mode: b'k', lo: 3425, hi: 3439, old: vec![3426], new: 3427 }));
        assert_eq!(taken, vec![0], "another NPC's block is not part of it");
        // Map flags: within 100 flags, no known group.
        let (step, _) = form(1042363741, &[], &[(1042363740, None)], known, flags(&[]));
        assert_eq!(step, Some(Step { mode: b'x', lo: 0, hi: 0, old: vec![1042363740], new: 1042363741 }));
    }

    #[test]
    fn a_lone_flag_is_a_step_only_from_an_empty_known_group() {
        let (step, _) = form(3427, &[], &[], known, flags(&[]));
        assert_eq!(step, Some(Step { mode: b'k', lo: 3425, hi: 3439, old: vec![], new: 3427 }));
        // Another flag of the group still on: not an exclusive use, shared as before.
        assert_eq!(form(3427, &[], &[], known, flags(&[3430])).0, None);
        // Not an NPC flag: shared as before.
        assert_eq!(form(9020, &[], &[], known, flags(&[])).0, None);
    }

    #[test]
    fn an_off_of_the_flag_itself_is_always_taken() {
        let (step, taken) = form(9020, &[], &[(9020, None)], known, flags(&[]));
        assert_eq!(step, None);
        assert_eq!(taken, vec![0], "off then on again: the off must not follow the on");
    }

    #[test]
    fn the_same_step_rule() {
        let step = Step { mode: b'b', lo: 3425, hi: 3439, old: vec![3426], new: 3427 };
        assert_eq!(judge(&step, flags(&[3420, 3426])), Judge::Same);
        assert_eq!(judge(&step, flags(&[3427])), Judge::Already);
        assert_eq!(judge(&step, flags(&[3428])), Judge::Different, "ahead");
        assert_eq!(judge(&step, flags(&[])), Judge::Different, "behind (no step yet)");
        assert_eq!(judge(&step, |_| None), Judge::Unread);
        let first = Step { mode: b'k', lo: 3425, hi: 3439, old: vec![], new: 3425 };
        assert_eq!(judge(&first, flags(&[])), Judge::Same);
        assert_eq!(judge(&first, flags(&[3426])), Judge::Different);
        let map = Step { mode: b'x', lo: 0, hi: 0, old: vec![1042363740], new: 1042363741 };
        assert_eq!(judge(&map, flags(&[1042363740])), Judge::Same);
        assert_eq!(judge(&map, flags(&[1042363741])), Judge::Already);
    }

    #[test]
    fn a_step_clears_only_what_is_on_then_sets_the_new_flag() {
        use std::cell::RefCell;
        let state = RefCell::new(vec![3426u32, 3430]);
        let read = |id: u32| Some(state.borrow().contains(&id));
        let set = |id: u32, on: bool| {
            let mut s = state.borrow_mut();
            s.retain(|&v| v != id);
            if on {
                s.push(id);
            }
            true
        };
        // A batch clears its whole range.
        let step = Step { mode: b'b', lo: 3425, hi: 3439, old: vec![3426], new: 3427 };
        assert_eq!(write(&step, read, set), 3);
        assert_eq!(*state.borrow(), vec![3427]);
        // A known group's step clears only its own offs.
        *state.borrow_mut() = vec![3426, 3430];
        let step = Step { mode: b'k', lo: 3425, hi: 3439, old: vec![3426], new: 3427 };
        write(&step, read, set);
        let mut s = state.borrow().clone();
        s.sort_unstable();
        assert_eq!(s, vec![3427, 3430]);
    }

    #[test]
    fn a_step_message_reads_back_and_is_checked() {
        let step = Step { mode: b'b', lo: 3425, hi: 3439, old: vec![3426], new: 3427 };
        let who = step.encode("Tar|nished");
        assert_eq!(Step::decode(&who, 3427), Some(("Tar|nished".to_string(), step.clone())));
        assert!(step.sane());
        let empty = Step { mode: b'k', lo: 3425, hi: 3439, old: vec![], new: 3425 };
        assert_eq!(Step::decode(&empty.encode("A"), 3425), Some(("A".to_string(), empty.clone())));
        assert!(empty.sane());
        assert!(!Step { mode: b'b', lo: 3000, hi: 3100, old: vec![], new: 3050 }.sane(), "too wide");
        assert!(!Step { mode: b'b', lo: 3425, hi: 3439, old: vec![3500], new: 3427 }.sane(), "old outside");
        assert!(!Step { mode: b'x', lo: 0, hi: 0, old: vec![], new: 3427 }.sane(), "nothing cleared, no group");
        assert_eq!(Step::decode("A|q|1|2|", 1), None);
    }

    #[test]
    fn the_known_groups_are_narrow_and_overlaps_pick_the_smallest() {
        assert!(KNOWN_GROUPS.iter().all(|&(lo, hi)| lo <= hi && hi - lo <= MAX_WIDTH));
        assert_eq!(known(4742), Some((4740, 4743)));
        assert_eq!(known(4744), Some((4740, 4744)));
        assert_eq!(known(3200), None);
    }
}
