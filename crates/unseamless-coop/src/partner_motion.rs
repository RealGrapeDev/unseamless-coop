//! Fork (2026-12-01): a meter for the partner's movement (owner: "I'm also noticing some of the choppy
//! movement I was talking about in seamless"). Every frame it reads the first remote player's physics
//! position (an entry at load status 4 = the normal active state, `ChrIns+0x1C8` active) and, every
//! `WINDOW` seconds while the partner moves, logs: frames and position updates per second, frames with
//! no change while moving (holds), the longest hold, the largest single step, and the step spread. A
//! choppy partner shows as few updates per second, long holds and large steps. Measurement only; no
//! position is written. One PC runs both games slowly on the test rig, so judge the numbers with a
//! second PC.

use std::sync::Mutex;
use std::time::Instant;

use eldenring::cs::WorldChrMan;
use fromsoftware_shared::Subclass;

const WINDOW: f32 = 5.0;
/// Steps below this (metres) count as "no change".
const STILL: f32 = 0.001;
/// Steps above this (metres) are not movement: the map moves its coordinate origin back towards zero to
/// keep the numbers small (owner), which shows as one jump of a whole block (32 m and the like).
const ORIGIN_SHIFT: f32 = 10.0;

struct Meter {
    last_pos: Option<(f32, f32, f32)>,
    started: Instant,
    frames: u32,
    updates: u32,
    holds: u32,
    run: u32,
    longest_hold: u32,
    max_step: f32,
    steps: Vec<f32>,
    moved: f32,
    shifts: u32,
    /// Frames seen per the partner's update-omission mode (ChrIns `omission_mode`: 0 every frame, 20 /
    /// 30 = every 20th / 30-fps style budget levels, 1 / 5, -2 no update).
    omission: std::collections::BTreeMap<i32, u32>,
}

impl Meter {
    fn new() -> Self {
        Self {
            last_pos: None,
            started: Instant::now(),
            frames: 0,
            updates: 0,
            holds: 0,
            run: 0,
            longest_hold: 0,
            max_step: 0.0,
            steps: Vec::new(),
            moved: 0.0,
            shifts: 0,
            omission: std::collections::BTreeMap::new(),
        }
    }
}

static METER: Mutex<Option<Meter>> = Mutex::new(None);

/// The first remote player's physics position and its update-omission mode, if one is active.
fn partner_position() -> Option<((f32, f32, f32), i32)> {
    crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array.
            let entry = unsafe { set.entries.as_ptr().add(i) };
            // SAFETY: plain field reads of the entry (raw bytes, no enum materialised).
            let (chr, status) = unsafe {
                (
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)),
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()),
                )
            };
            let Some(chr) = chr else { continue };
            if Some(chr.as_ptr() as usize) == main || status != 4 {
                continue;
            }
            // SAFETY: an entry at the normal active status: its ChrIns modules are wired.
            let base = unsafe { chr.as_ref() }.superclass();
            if !base.chr_flags1c8.is_active() {
                continue;
            }
            let p = base.modules.physics.position;
            // SAFETY: the enum field read as its i32 representation (no enum materialised).
            let omission = unsafe { std::ptr::read(std::ptr::addr_of!(base.omission_mode).cast::<i32>()) };
            return Some(((p.0, p.1, p.2), omission));
        }
        None
    })
    .flatten()
}

/// Live switch `partner_full_update`: every other player's character is updated every frame. Static
/// analysis of 2.7.2.0: WorldChrMan's update (`0x1405113A0`, gate at `0x14051185A`) updates a character
/// with omission mode N > 0 only every Nth frame; `CalcOmissionLevel` (`0x140510120`, once per frame)
/// gives remote players 0 while the near budget lasts, then 2 (every other frame), 5 or 30; the received
/// position is followed inside that update, so the partner moves only on those frames.
/// `omission_mode_override` (ChrIns +0xB8) = 0 is honoured by every path, and the game resets it, so it
/// is written at the moment the game reads it: on entry to `CalcOmissionLevel` (owner: "find the correct
/// moments ... rather than spamming them"), with the `force_update` flag (+0x1C4 bit 1, cleared by the
/// game's update stages) set there too.
const OMISSION_OFFSET: usize = 0x1_4051_0120 - 0x1_4000_0000;
const OMISSION_PROLOGUE: [u8; 14] = [0x40, 0x55, 0x48, 0x83, 0xEC, 0x50, 0x48, 0x8B, 0x81, 0xD0, 0xF1, 0x01, 0x00, 0x48];
/// Live switch `fast_sync`: this game sends its player's movement every frame. Static analysis: the
/// player's PadManipulator (`0x1403D99F0`, every frame) sends a sync message when the session's 67 ms
/// timer is due (`0x140CB1360`, CSSessionManager+0x1CC vs 0.067 at `0x142B9F820`; ~12/s at 60 fps) or
/// when PlayerIns+0x705 is set (read and cleared at `0x1403D9A84`, inside that function). Set on entry to
/// it, so the very check that reads it sends.
const SYNC_SEND_OFFSET: usize = 0x1_403d_99f0 - 0x1_4000_0000;
const SYNC_SEND_PROLOGUE: [u8; 17] =
    [0x48, 0x89, 0x5C, 0x24, 0x10, 0x56, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x81, 0xA8, 0x00, 0x00, 0x00];

fn code_reads(site: usize, expected: &[u8]) -> bool {
    // SAFETY: reads of the mapped image's .text at charted function entries.
    (0..expected.len()).all(|i| unsafe { ((site + i) as *const u8).read_volatile() } == expected[i])
}

fn in_session() -> bool {
    crate::sdk::with_instance::<eldenring::cs::CSSessionManager, _>(|s| {
        matches!(crate::session::read(s).lobby_state, eldenring::cs::LobbyState::Host | eldenring::cs::LobbyState::Client)
    })
    .unwrap_or(false)
}

/// Hook the two moments (boot, with `gameplay.solo_rules`).
pub fn install(base: usize) {
    type Body = fn();
    let hooks: [(&str, usize, &[u8], Body); 2] = [
        ("update-rate decision", base + OMISSION_OFFSET, &OMISSION_PROLOGUE, before_omission),
        ("player sync send", base + SYNC_SEND_OFFSET, &SYNC_SEND_PROLOGUE, before_sync_send),
    ];
    for (name, site, bytes, body) in hooks {
        if !code_reads(site, bytes) {
            log::warn!("partner_motion: the {name} at {site:#x} does not read as expected; not hooked");
            continue;
        }
        // SAFETY: a byte-checked function entry with no relative instructions in the stolen bytes; the
        // callback writes only the game's own per-character fields named above, on the game's thread.
        let hook = unsafe {
            ilhook::x64::hook_closure_jmp_back(
                site,
                move |_regs: *mut ilhook::x64::Registers| {
                    let _ = std::panic::catch_unwind(body);
                },
                ilhook::x64::CallbackOption::None,
                ilhook::x64::HookFlags::empty(),
            )
        };
        match hook {
            Ok(h) => {
                std::mem::forget(h);
                log::info!("partner_motion: {name} hooked at {site:#x}");
            }
            Err(e) => log::warn!("partner_motion: {name} hook failed: {e:?}"),
        }
    }
}

/// On entry to `CalcOmissionLevel`: every other player's character is updated this frame.
fn before_omission() {
    if !crate::solo_rules::live_partner_full_update() {
        return;
    }
    let _ = crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
        let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize);
        let set = &wcm.player_chr_set;
        for i in 0..set.capacity as usize {
            // SAFETY: an index inside the set's entry array.
            let entry = unsafe { set.entries.as_ptr().add(i) };
            // SAFETY: plain reads of the entry's pointer and status (raw byte).
            let (chr, status) = unsafe {
                (
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_ins)),
                    std::ptr::read(std::ptr::addr_of!((*entry).chr_load_status).cast::<u8>()),
                )
            };
            let Some(chr) = chr else { continue };
            let addr = chr.as_ptr() as usize;
            if Some(addr) == main || status != 4 {
                continue;
            }
            // SAFETY: a remote player at the normal active status; its own force-update bit (+0x1C4 bit 1)
            // and its i32 update-rate override (+0xB8), written raw (the game also stores values the SDK's
            // enum lacks), at the moment the game reads them.
            unsafe {
                let flags = (addr + 0x1c4) as *mut u8;
                flags.write_volatile(flags.read_volatile() | 0x02);
                ((addr + 0xb8) as *mut i32).write_volatile(0);
            }
        }
    });
}

/// On entry to the player's sync send: send this frame (in a session).
fn before_sync_send() {
    if !crate::solo_rules::live_fast_sync() || !in_session() {
        return;
    }
    let _ = crate::sdk::with_active_main_player(|p| {
        // SAFETY: the active local PlayerIns's own "send the sync now" byte, read by the function this
        // hook is entering.
        unsafe { ((p as *mut eldenring::cs::PlayerIns as usize + 0x705) as *mut u8).write_volatile(1) };
    });
}

/// Call every frame on the game thread.
pub fn tick() {
    let _ = std::panic::catch_unwind(|| {
        let Ok(mut guard) = METER.try_lock() else { return };
        let Some((pos, omission)) = partner_position() else {
            *guard = None;
            return;
        };
        let m = guard.get_or_insert_with(Meter::new);
        m.frames += 1;
        *m.omission.entry(omission).or_insert(0) += 1;
        if let Some(last) = m.last_pos {
            let step = ((pos.0 - last.0).powi(2) + (pos.1 - last.1).powi(2) + (pos.2 - last.2).powi(2)).sqrt();
            if step > ORIGIN_SHIFT {
                m.shifts += 1;
            } else if step > STILL {
                m.updates += 1;
                m.run = 0;
                m.max_step = m.max_step.max(step);
                m.moved += step;
                if m.steps.len() < 4096 {
                    m.steps.push(step);
                }
            } else {
                m.holds += 1;
                m.run += 1;
                m.longest_hold = m.longest_hold.max(m.run);
            }
        }
        m.last_pos = Some(pos);
        let secs = m.started.elapsed().as_secs_f32();
        if secs < WINDOW {
            return;
        }
        if m.moved > 1.0 {
            let n = m.steps.len().max(1) as f32;
            let mean = m.steps.iter().sum::<f32>() / n;
            let spread = (m.steps.iter().map(|s| (s - mean).powi(2)).sum::<f32>() / n).sqrt();
            log::info!(
                "partner_motion: {:.0} frames/s, {:.0} position updates/s, {} holds (longest {} frames), \
                 step mean {:.3} m spread {:.3} m max {:.2} m, moved {:.1} m in {:.1} s ({} origin shifts skipped);                  update modes {:?}, forced every frame {}",
                m.frames as f32 / secs,
                m.updates as f32 / secs,
                m.holds,
                m.longest_hold,
                mean,
                spread,
                m.max_step,
                m.moved,
                secs,
                m.shifts,
                m.omission,
                crate::solo_rules::live_partner_full_update()
            );
        }
        let last = m.last_pos;
        *m = Meter::new();
        m.last_pos = last;
    });
}
