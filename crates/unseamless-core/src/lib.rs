//! Platform-independent core for **unseamless-coop**.
//!
//! Everything here is pure Rust with no dependency on the game, the `fromsoftware-rs` SDK, or
//! Windows — so it compiles and **runs its tests natively on the host** (`scripts/test-core.sh`).
//! The game-bound `unseamless-coop` cdylib crate wires this logic into the live game.
//!
//! Keeping the decision logic here (config, scaling math, the session/sync model, protocol
//! message types) means the parts most prone to subtle bugs are the parts we can actually
//! verify locally; the cdylib stays a thin, mostly-mechanical binding layer.

/// Environment variable our launcher sets before starting the game, and the cdylib's EAC guard
/// requires (absent → the mod aborts the process). Defined here, in the dependency both the
/// `launcher` and the `unseamless-coop` cdylib share, so the two can't drift out of sync — a
/// mismatch would silently abort every legitimate launch. It must only ever be set per-launch by
/// the launcher, never as a persistent user environment variable (that would disarm the guard).
pub const LAUNCH_MARKER: &str = "UNSEAMLESS_LAUNCH";

pub mod banners;
pub mod boss_clear;
pub mod boss_intro;
pub mod boss_start;
pub mod boss_target;
pub mod build_check;
pub mod combat;
pub mod config;
pub mod crypto;
pub mod cutscene;
pub mod death_debuffs;
pub mod death_restart;
pub mod diagnostics;
pub mod dlnw3d;
pub mod fight_mark;
pub mod flag_flutter;
pub mod fog_rules;
pub mod framing;
pub mod game_state;
/// The in-overlay rig-testing guide engine. Debug-only (`dev`/test/`diag` profiles): the shipping
/// `release` build strips it entirely, since there is no rig in a player's hands.
#[cfg(debug_assertions)]
pub mod guide;
pub mod guest_body;
pub mod hand_wait;
pub mod home_flags;
pub mod leave_lock;
pub mod loader;
pub mod log_budget;
pub mod melina;
pub mod melina_mirror;
pub mod menu;
pub mod motion;
pub mod nearby;
pub mod notifications;
pub mod npc_look;
pub mod npc_signs;
pub mod own_scene;
pub mod owner_table;
pub mod pad;
pub mod pad_glyphs;
pub mod palette;
pub mod party_loss;
pub mod party_place;
pub mod pass_time;
pub mod peer;
pub mod protocol;
pub mod rest_lock;
pub mod reward_tail;
pub mod revive;
pub mod roster;
pub mod roundtable;
pub mod saves;
pub mod scaling;
pub mod scrub;
pub mod send_budget;
pub mod session_join;
pub mod session_state;
pub mod settings;
pub mod spectate;
pub mod spirits;
pub mod stay_connected;
pub mod story_class;
pub mod story_repair;
pub mod talk_keys;
pub mod temp_flags;
pub mod title_leave;
pub mod transport;
pub mod util;
pub mod wipe;
pub mod world_mirror;
