//! Lock the in-game time of day to a configured `hour:minute`.
//!
//! When [`world_time.lock`](unseamless_core::config::WorldTime::lock) is on, it re-asserts the game's
//! time *target* (`WorldAreaTime::request_time` — an SDK-charted **setter** for `target_hour` /
//! `target_minute` / `target_second`, not a game routine) **every frame**, so the clock is held at
//! the chosen time instead of progressing — a permanent day/night setting. Re-asserting each frame
//! (rather than once) pins it regardless of whether the engine treats the target as a one-shot jump
//! or a continuously-steered setpoint: it keeps getting pulled back. Lock off → we stop re-asserting,
//! normal progression resumes. A state write, like `session_limit` / `seamless`; off by default.
//!
//! **Mechanism confirmed on the rig:** locking to 22:00 at the default `FrameBegin` phase held the
//! clock steady for several minutes — no creep, no jitter — so the per-frame `request_time` re-assert
//! is sufficient on its own. (A later task phase, or zeroing `time_passage_multiplier`, were the
//! fallbacks if the game's own time task had clobbered our write; the rig showed neither is needed.)
//!
//! Host-enforced (synced across the party): the world-time lock is part of the shared subset
//! ([`SharedSettings`](unseamless_core::protocol::SharedSettings)), so a client adopts the host's
//! `lock`/`hour`/`minute` and the whole party shares time-of-day, rather than each player locking
//! their own.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use eldenring::cs::WorldAreaTime;
use unseamless_core::util::Latch;

/// Fork (2026-12-02; owner: "find the correct moments ... rather than spamming them"). Static analysis
/// of 2.7.2.0: `WorldAreaTimeImp::Update` (`0x140644EC0`, every frame) applies a pending target time
/// (+0x28/+0x2C/+0x30), resets it to -1, and **on a host sends packet 0x53 to every guest**: the old
/// per-frame `request_time` made a locked host send one every frame. Now a hook on Update, before it runs:
/// a pending target other than the lock (a grace's pass-time, an event script, the host's packet, the
/// load restore) becomes the lock; with none pending and the clock off the lock, the lock is requested
/// once. The per-frame write remains only if the hook could not be installed.
const WORLD_TIME_UPDATE_OFFSET: usize = 0x1_4064_4ec0 - 0x1_4000_0000;
const WORLD_TIME_UPDATE_PROLOGUE: [u8; 18] =
    [0x48, 0x89, 0x5C, 0x24, 0x10, 0x48, 0x89, 0x6C, 0x24, 0x20, 0x56, 0x57, 0x41, 0x56, 0x48, 0x83, 0xEC, 0x50];
static HOOKED: AtomicBool = AtomicBool::new(false);
static LOCK_ON: AtomicBool = AtomicBool::new(false);
/// The locked (hour, minute), packed as hour << 8 | minute.
static LOCK_AT: AtomicU32 = AtomicU32::new(0);

fn install_update_hook() {
    let base = match unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleA(windows::core::PCSTR::null()) } {
        Ok(h) => h.0 as usize,
        Err(_) => return,
    };
    let site = base + WORLD_TIME_UPDATE_OFFSET;
    // SAFETY: reads of the mapped image's .text at a charted function entry.
    let ok = (0..WORLD_TIME_UPDATE_PROLOGUE.len()).all(|i| unsafe { ((site + i) as *const u8).read_volatile() } == WORLD_TIME_UPDATE_PROLOGUE[i]);
    if !ok {
        log::warn!("world-time: the clock update at {site:#x} does not read as expected; the lock writes every frame");
        return;
    }
    // SAFETY: a byte-checked function entry with no relative instructions in the stolen bytes; the
    // callback edits only the clock's own pending target, on the thread running its update.
    let hook = unsafe {
        ilhook::x64::hook_closure_jmp_back(
            site,
            |regs: *mut ilhook::x64::Registers| {
                let _ = std::panic::catch_unwind(|| {
                    let this = (*regs).rcx as *mut WorldAreaTime;
                    if this.is_null() || !LOCK_ON.load(Ordering::Relaxed) {
                        return;
                    }
                    let at = LOCK_AT.load(Ordering::Relaxed);
                    let (hour, minute) = (at >> 8, at & 0xff);
                    let t = &mut *this;
                    let pending = t.target_hour != u32::MAX;
                    let off = (u32::from(t.clock.hours()), u32::from(t.clock.minutes())) != (hour, minute);
                    if (pending && (t.target_hour, t.target_minute) != (hour, minute)) || (!pending && off) {
                        t.request_time(hour, minute, 0);
                    }
                });
            },
            ilhook::x64::CallbackOption::None,
            ilhook::x64::HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            HOOKED.store(true, Ordering::Relaxed);
            log::info!("world-time: clock update hooked at {site:#x}");
        }
        Err(e) => log::warn!("world-time: clock update hook failed: {e:?}"),
    }
}

use crate::feature::{Feature, Tick};

#[derive(Default)]
pub struct WorldTimeLock {
    /// Classifies the locked time so we announce a change once, not every frame. `(hour, minute)`.
    latch: Latch<(u32, u32)>,
}

impl WorldTimeLock {
    pub fn new() -> Self {
        install_update_hook();
        Self::default()
    }
}

impl Feature for WorldTimeLock {
    fn name(&self) -> &'static str {
        "world-time-lock"
    }

    // Default phase (`FrameBegin`): plain time state, rig-confirmed not frame-order-sensitive — the
    // per-frame re-assert holds the clock here without needing a later phase (see the module docs).

    fn on_frame(&mut self, _tick: Tick) {
        let (lock, hour, minute) =
            crate::state::with(|c| (c.world_time.lock, c.world_time.hour, c.world_time.minute));
        LOCK_ON.store(lock, Ordering::Relaxed);
        if !lock {
            return; // stop re-asserting → normal time progression resumes
        }
        // Defensive clamp before writing live game memory: config + the menu already bound these, and
        // the host-synced path clamps on decode too, but this feature shouldn't trust every path did so
        // — mirrors session_limit.
        let (hour, minute) = (hour.min(23), minute.min(59));
        LOCK_AT.store(hour << 8 | minute, Ordering::Relaxed);
        if HOOKED.load(Ordering::Relaxed) {
            // The hook on the clock's update holds it (and sends the host's packet only on a change).
            crate::features::announce_held(
                &mut self.latch,
                (hour, minute),
                || format!("world time locked to {hour:02}:{minute:02}"),
                || format!("Time of day locked to {hour:02}:{minute:02}"),
            );
            return;
        }

        // Re-assert the target every frame to pin the clock. `None` = no WorldAreaTime singleton yet
        // (menu / loading) — nothing to hold, retry next frame.
        let live = crate::sdk::with_instance_mut::<WorldAreaTime, _>(|t| t.request_time(hour, minute, 0))
            .is_some();
        if !live {
            return;
        }

        // Announce once on enable/change; silent on the per-frame re-assert (the shared helper logs
        // only First/Changed, and the lazy messages mean the steady-state path allocates nothing).
        crate::features::announce_held(
            &mut self.latch,
            (hour, minute),
            || format!("world time locked to {hour:02}:{minute:02}"),
            || format!("Time of day locked to {hour:02}:{minute:02}"),
        );
    }
}
