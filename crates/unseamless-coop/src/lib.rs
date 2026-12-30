//! unseamless-coop — a Rust rewrite of the Elden Ring Seamless Co-op (ERSC) mod, built on the
//! [`fromsoftware-rs`](https://github.com/vswarte/fromsoftware-rs) SDK.
//!
//! `DllMain` inits logging and spawns an init thread that hands off to [`app::install`], which
//! waits for the game's task system, loads config, and registers each [`feature::Feature`] as a
//! recurring frame task. The platform-independent decision logic lives in the `unseamless-core`
//! crate (host-tested); this crate binds it to the live game. The upstream `ersc.dll` is kept
//! locally under `reference/` (gitignored) for behavioral study — never copied (see AGENTS.md).

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows::Win32::Foundation::HINSTANCE;
use windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows::core::BOOL;

mod actionq;
mod app;
#[cfg(feature = "bridge")]
mod bridge;
// The bridge is a loopback TCP listener; it must never ship. The rig builds it under the `diag`
// profile (debug-assertions ON); a release build has debug-assertions OFF, so enabling the feature
// there fails the build loudly instead of silently embedding a listener in the shipped DLL.
#[cfg(all(feature = "bridge", not(debug_assertions)))]
compile_error!("the `bridge` feature must not be enabled in a release build (use the `diag` profile)");
mod clipboard;
mod config;
mod coop;
mod crashdump;
mod debug_panel;
mod door_watch;
mod draw_watch;
mod objact_watch;
mod wall_watch;
mod sign_watch;
mod diag;
mod feature;
mod features;
mod forward;
mod guard;
// Rig-testing guide subsystem (debug-only; stripped from release — there's no rig in a player's
// hands). `guide_log` tees log lines to the engine; `rig_guide` is the pinned-banner channel to the
// overlay; the engine itself is `unseamless_core::guide`, driven by `features::rig_guide`.
#[cfg(debug_assertions)]
mod guide_log;
mod heapcheck;
mod hook;
mod input;
mod logbuf;
mod logger;
mod mods;
mod native_draw;
mod notify;
mod overlay;
mod patch;
mod playstate;
mod privacy;
mod proxy;
#[cfg(debug_assertions)]
mod rig_guide;
mod saves;
mod sdk;
mod session;
mod session_flow;
mod session_probe;
mod state;
mod coop_messages;
mod flag_sync;
mod follow_host;
mod game_banner;
mod partner_motion;
mod progress;
mod travel;
mod rebuild_players;
mod revive_players;
mod stamina_watch;
mod talk_sync;
// Melina at a grace on both screens (docs/plans/2026-12-07c/07-melina-on-both-screens.md).
mod melina_mirror;
mod mem_ask;
mod boss_intro;
mod cutscene_watch;
mod hand_waits;
mod guest_body;
mod rest_lock;
mod scene_drain;
mod net_watch;
mod send_budget;
mod runes;
mod boss_rules;
mod boss_start;
mod party_view;
mod guest_alone;
mod boss_watch;
mod build_info;
mod grace_watch;
mod world_load;
mod join_speed;
mod show_players;
mod horse_watch;
mod net_trace;
mod combat_watch;
mod combat_caps;
mod enemy_sync;
mod claim_watch;
mod parry_sole;
mod boss_clear;
mod instant_join;
mod instant_leave;
mod leave_watch;
mod leave_lock;
mod pseudo_multi;
#[cfg(feature = "profile-session")]
mod profile_session;
mod ending;
mod items_both;
mod quest_watch;
mod grace_map;
mod world_mirror;
mod temp_life;
mod fight_mark;
mod pad_glyphs;
mod session_items;
mod guest_objacts;
mod solo_feel;
mod respawn_target;
mod spectate_hud;
mod spectate_items;
mod spirit_share;
mod solo_rules;
mod stay_connected;
mod steam;
mod steam_ready;
mod item_popup;

/// Our own module handle, captured in `DllMain`, so the init thread can find the game folder (and
/// the `mods/` dir next to it) regardless of the process working directory.
pub(crate) static SELF_MODULE: AtomicUsize = AtomicUsize::new(0);

// Only DLL_PROCESS_ATTACH is handled, deliberately. We register tasks into the game's task pool
// that hold pointers and vtables into this DLL's image; the SDK has no way to unregister them,
// so the DLL must stay resident for the process lifetime. Do NOT add a DLL_PROCESS_DETACH
// cleanup path: unloading while a task is registered is a use-after-free.
#[unsafe(no_mangle)]
unsafe extern "system" fn DllMain(module: HINSTANCE, reason: u32, _: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        SELF_MODULE.store(module.0 as usize, Ordering::Relaxed);
        // EAC safety FIRST, synchronously: if our launcher didn't start the game, abort before
        // anything else runs (this does not return in that case). See `guard`. It only ever
        // *aborts* (never unwinds), so it stays outside the firewall below and keeps its hard
        // guarantee.
        guard::ensure_launched_by_us_or_abort();
        // FFI firewall: the loader calls `DllMain` across this `extern "system"` boundary, so a
        // panic must never unwind out of it (UB into the Windows loader, with no abort to stop it
        // now that every shipped profile is `panic = "unwind"` — see docs/FFI-UNWIND-AUDIT.md). The
        // only realistic panic here is `thread::spawn` failing to create the init thread; contain
        // it so a failure degrades to "unmodded but running" instead of UB.
        //
        // Off the loader lock and off the main thread: the init thread loads config, brings up
        // logging, loads other mods, waits for the task system, then registers per-frame tasks.
        // `wait_for_instance` must not run on the main thread (it blocks on main-thread init).
        if std::panic::catch_unwind(|| {
            std::thread::spawn(app::install);
        })
        .is_err()
        {
            // The panic hook isn't installed until `app::install` runs, so this path predates it — a
            // best-effort stderr line is all we can manage, and even that is itself wrapped: `eprintln!`
            // panics on a stderr write error, which here would unwind into the loader.
            let _ = std::panic::catch_unwind(|| {
                eprintln!("unseamless-coop: init-thread spawn panicked in DllMain; running unmodded");
            });
        }
    }
    true.into()
}
