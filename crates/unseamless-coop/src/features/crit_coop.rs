//! Crit co-op: let co-op partners damage an enemy during a critical (riposte / backstab / guard
//! counter) animation, instead of the enemy being invulnerable to everyone but the player who
//! landed the crit. Ported from the sibling `er-crit-coop` mod (same author/SDK) into this project's
//! [`Feature`] model. Host-enforced like [`death_debuffs`](super::death_debuffs) so the whole party
//! agrees on the rule; on by default.
//!
//! ## Mechanism (RE note, so it can be re-derived after a game update)
//! Vanilla makes the crit victim invulnerable for the crit window via TAE "Event Type 0, action 67
//! (Invincible excluding Throw Attacks)" — a runtime flag on the enemy's `ChrIns`, not reachable
//! from `regulation.bin` params. The `fromsoftware-rs` SDK exposes it as a typed field
//! (`CSChrActionFlagModule` `action_modifiers_flags::invincible_excluding_throw_attacks_defender`, bit 3 of the word at
//! +0x40; bit 2 is action 68, invincible during a throw as the attacker).
//!
//! ## Build 25: the hit gate (PORT item 157)
//! Build 24 never opened a crit (owner, 2026-12-08: "While the guest was performing the critical hit animation, I was
//! unable to hit the enemy. when the host performed the animation, the guest was also unable to hit the enemy."). Two
//! reasons (research of 2026-12-08, static analysis of 2.7.2.0 and the build 24 census, read-only):
//! - The walk only touched entries at load status 2, but in 2.7.2.0 a live character's `ChrSetEntry` reads 4 at +8 (the
//!   SDK's `chr_load_status`) and 4 at +9 (`chr_update_type` in the SDK, the entry's target state): the host's census
//!   had 15 enemies at 4/4 and 45 at 2/2 (inactive), and every player at 4/4. It never reached a live enemy.
//! - The refusal is made when a hit is applied, not when a flag is read in some later phase: the damage apply
//!   `0x140444BD0` (rdi = the victim's damage module, rsi = the attacker, rbx = the damage struct) loads the victim's
//!   action-modifier word at `0x140444C61` (three
//!   loads through the owner `ChrIns`, its module container and the action-flag module) and skips the hit when bit 2 is
//!   set, or when bit 3 is set and the damage struct's byte +0xD9 is not 2. Network hits are applied from the
//!   WorldChrMan task of group 0x4A, which can run before the PostPhysics clear of build 23/24 did anything. The
//!   struct's +0xD9 value 2 is the hit bit 3 lets through (the throw's own damage, as action 67's name says; static
//!   reading only: the apply then passes the throw marker on).
//!
//! So the hook sits on those three loads ([`CRIT_GATE_PROLOGUE`], 15 bytes; nothing in the executable jumps into them,
//! checked 2026-12-08) and is register-only: with nothing to open it runs the game's own three loads (ilhook's moved
//! copy, then back after them); to open a hit it redoes the loads itself, hands the game the word with bit 3 cleared in
//! rcx (never in memory) and goes on after the loads ([`CRIT_GATE_RESUME_OFFSET`]). A hit is opened ([`gate_verdict`])
//! when crit co-op is on (the host-synced setting and the live switch `crit_every_enemy`, an atomic the frame tick
//! sets, and this game is in a session: solo play keeps every vanilla answer), bit 3 is set, bit 2 is not, the struct
//! is not the throw's own hit, the attacker is a `PlayerIns` (this player or a copy of a partner) and not the thrower,
//! the victim is not a `PlayerIns` and its chr type is not friendly, and the victim is in a crit: its throw node says
//! thrown (4/6) or it was seen thrown within [`TAIL_MS`] (the get-up; a small atomic table the frame walk fills). The
//! thrower is the victim's throw node `counter_party` (the SDK's `CSPairAnimNode` field, a `FieldInsHandle`), read live
//! while thrown and kept in the tail table for the get-up; a hit whose attacker's handle is the thrower's keeps the
//! vanilla answer (the player doing the crit gets no extra hits, review of PORT item 157). The victim is the damage
//! module's owner (+0x8 of the module, the getter `0x14043D2E0` the apply calls; the hook checks rax against it).
//! Everything else keeps the vanilla answer.
//!
//! The hook may run on any of the game's task threads: raw guarded reads (no pointer below 0x10000), atomics only, no
//! lock, log line or allocation. It counts the hits it opened per path and refusals of a player's hit with no throw
//! seen, and keeps the last few in an atomic ring; the frame tick writes the lines (capped). The path is told by the
//! apply's return address (review of item 157: the apply's 4th argument r9b is 1 on local paths too): the 0x0F
//! receive's call ([`CRIT_NETWORK_RETURN_OFFSET`]) is "network", every other caller "local".
//!
//! ## Build 26: hits while thrown, the window, no stance (docs/plans/2026-12-09/05-crit-coop-hits-and-stance.md, PORT 162)
//! Build 25's gate opened hits only on the last thrown frame and in the 3 s tail: the other player's swings never
//! reached slot 7 while the enemy was thrown, and the tail hits took stance (a boss broke stance 6 times in 70 s).
//! Static, 2.7.2.0 (read-only, PORT item 162 R-a1): the hit test `0x14044AF50` (rcx = the damage struct, rdx = the
//! victim, r8 = the attacker; one caller, the damage manager's pair dispatch) refuses before slot 7 on the victim's
//! debug word (+0x538 bit 3), the struct's +0x54 = 3, a position test, and the may-hit `0x1404449D0` (rcx = the
//! attacker's damage module, rdx = the victim, r8 = the struct): dead, the victim's vtable slot +0x1D8 (enemies
//! `0x1403F3DC0`: action-modifier bits 0, 1, 4, 5 and ChrIns+0x1C5 bit 4; bit 3, the crit flag, is not read there), the
//! action-flag module's +0x210 bit 0, then the team test. Nothing on that path reads the throw node.
//! - Decision 1 (live switch `crit_thrown_hits`): a register-only hook on the may-hit's invincibility call
//!   ([`CRIT_INVINCIBLE_PROLOGUE`], 17 bytes, four plain instructions ending with the vtable call; no branch into
//!   them) answers "not invincible" and goes on after the call ([`CRIT_INVINCIBLE_RESUME_OFFSET`]) only in the gate's
//!   case: the hit test's normal-hit call (the may-hit's return address, [`CRIT_MAYHIT_NORMAL_RETURN_OFFSET`]), a
//!   session with crit co-op on, a `PlayerIns` attacker that is not the thrower, an enemy not friendly, throw node 4/6
//!   (`combat::thrown_hit_allowed`). Every other call runs the game's own test (ilhook's moved copy). The apply's gate
//!   below then opens bit 3 as in build 25.
//! - The probe: a log-only hook at the hit test's entry ([`CRIT_HIT_TEST_PROLOGUE`]) counts, per thrown enemy, the
//!   hit-test calls by a non-thrower player and the first test that would refuse each (`combat::hit_exit`, read from
//!   the same fields); the apply's gate counts the slot-7 hits while thrown. One line per crit at its window's end:
//!   `crit co-op: enemy cid {cid} thrown {ms} ms: hit-test calls by non-thrower {n}, exits by ...` (n = 0: the filter
//!   is before the hit test, the collision layer).
//! - Decision 2: the thrower is the enemy's `counter_party` handle, else (the copy view) a player of this game whose
//!   own throw node says thrower (3/5) in this crit ([`THROWERS`], the tick's player walk); the 60 s totals count
//!   handle matches, copy-view matches and no matches.
//! - Decision 3 (with `crit_thrown_hits`): the window is the thrown phase plus while bit 3 stays up after the get-up
//!   (`combat::crit_window_open`, at most `CRIT_WINDOW_MAX_MS` after it), not a fixed 3 s tail. Off: build 25's tail.
//! - Decision 4 (live switch `crit_stance_kept`, R-b1): the super-armor (stance) damage `0x14047E4E0` and the toughness
//!   damage `0x140487230` both take the damage struct's +0x100 times +0x244; the gate writes 0.0 to +0x100 of an opened
//!   hit's struct (HP damage untouched), only in the apply that runs. R-b2: the stance (`CSChrSuperArmorModule`
//!   `sa_durability`) at thrown, get-up and the window's end, one line per crit.
//!
//! ## Build 27: an opened hit keeps the throw (docs/plans/2026-12-09b/08-crit-hit-keeps-the-throw.md, PORT 177)
//! Static, 2.7.2.0 (read-only): the apply `0x140444BD0` writes the damage struct's byte +0x24 (`0x1406914D0`'s answer)
//! just before the gate's loads; the real apply `0x140449E10` (one caller, `0x140444D1A`, its stack byte 0 on the opened
//! path) then reads it once: a hit whose +0xD9 starts no throw and whose +0x70 is negative hands the victim's throw
//! module (+0x88) to `0x140481180` when +0x24 is above 0, which ends the throw node's state (4 / 6 -> 0) unless it is 1
//! or 2. Nothing else after the gate reads +0x24. Decision 1 (live switch `crit_hit_no_release`): the gate writes 0 to
//! +0x24 of an opened hit while the enemy is thrown (`combat::release_byte_kept`); HP damage, +0x70 and the rest stay.
//! The throw-module checks before the apply (`0x140480CF0` / `0x140480D30`, both true: no apply) ask the throw node's
//! own state queries (`0x140482C60` == 1, `0x140482CB0`). Each opened hit gets a line (first 40 a session): the three
//! bytes, the throw state at the hit and a frame later, the enemy's animation over the next two frames.
//!
//! ## Which enemies (live switch `crit_every_enemy`)
//! Build 23 and the upstream port cleared the flag on every character of `open_field_chr_set` only, every frame, crit
//! or not. With `crit_every_enemy` on (default) the frame walk reads every map character set (the open field and the
//! map-block sets; never the player, ghost, spirit-summon or debug sets), only entries at status 4 and target 4, never a
//! friendly character, and writes nothing: it fills the tail table and the lines. Off: build 23's open-field clear
//! (the hook then opens nothing).
//!
//! ## The probe (build 25, docs/plans/2026-12-08/14-smaller-logs-and-missing-probes.md decision 3, PORT item 156)
//! One line per crit stage the walk sees: an enemy's throw node turning "thrown" (4/6), its get-up (the node leaving
//! 4/6), and a player in this game starting a throw (3/5) with no enemy seen thrown in that frame. At most
//! [`CRIT_LINES`] a session, then one cap line.
//!
//! ## Why this phase / why it's safe
//! The walk registers in `WorldChrMan_PostPhysics` (the project's worked example) and reads the sets through
//! `presence_probe::walk_entries` (raw entry reads, no reference to an enum field); only entries at 4/4 are
//! dereferenced, and `chr_flags1c8.is_active()` is still checked before `modules` is touched. Build 23's open-field
//! clear (switch off) keeps its read-modify-write of the flag word in this phase.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering, fence};

use eldenring::cs::{
    CSChrThrowModule, CSPairAnimNode, CSSessionManager, CSTaskGroupIndex, CSThrowNode, ChrIns, ChrInsModuleContainer, ChrSet, LobbyState,
    WorldChrMan,
};
use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::combat::{HitExit, ThrownHit};
use unseamless_core::util::Latch;

use crate::feature::{Feature, Tick};
use crate::features::presence_probe::{walk_entries, STATUS_ACTIVE};
use unseamless_core::log_budget::{CRIT_LINES, CRIT_SOLO_LINES, Admit, Lines, Per, cap_line};

/// The flag's bit in the action-modifier word (`CSChrActionFlagModule+0x40`, research R3: the TAE action-flag handler
/// `0x140427BC0` of 2.7.2.0 still sets this bit of that word).
const FLAG_BIT: u64 = 1 << 3;
/// Bit 2 of the same word (action 68, invincible during a throw as the attacker): the apply skips the hit on it before
/// bit 3 is looked at, so the hook leaves such a hit alone.
const THROW_ATTACKER_BIT: u64 = 1 << 2;

/// The damage apply's load of the victim's action-modifier word (three 64-bit loads: the module container from the
/// owner `ChrIns`, the action-flag module from it, the word from that), 2.7.2.0. Found from the apply `0x140444BD0`
/// (called by the hit function's slot-7 path and by the 0x0F receive, crit25 research 2026-12-08).
const CRIT_GATE_OFFSET: usize = 0x1_4044_4c61 - 0x1_4000_0000;
/// The three loads (15 bytes, every byte ilhook moves; no relative operand, no relocation).
const CRIT_GATE_PROLOGUE: [u8; 15] = [0x48, 0x8B, 0x88, 0x90, 0x01, 0x00, 0x00, 0x48, 0x8B, 0x41, 0x08, 0x48, 0x8B, 0x48, 0x40];
/// Right after the three loads (the bit 2 test), where an opened hit goes on with rax and rcx as the loads leave them.
const CRIT_GATE_RESUME_OFFSET: usize = 0x1_4044_4c70 - 0x1_4000_0000;
/// The damage apply's entry and its frame (`mov [rsp+18h],rbx; push rbp; push rsi; push rdi; sub rsp,30h`): at the
/// gate the apply's return address is [`APPLY_RETURN_AT`] above rsp (three pushes and 0x30).
const CRIT_APPLY_OFFSET: usize = 0x1_4044_4bd0 - 0x1_4000_0000;
const CRIT_APPLY_PROLOGUE: [u8; 12] = [0x48, 0x89, 0x5C, 0x24, 0x18, 0x55, 0x56, 0x57, 0x48, 0x83, 0xEC, 0x30];
const APPLY_RETURN_AT: usize = 0x48;
/// The 0x0F receive's (`parry_sole`'s `RECEIVE_OFFSET`, `0x14050F520`) call of the apply, its return address: the one
/// network path (review of item 157: r9b = 1 also comes from local callers, so it does not tell the paths apart).
const CRIT_NETWORK_RETURN_OFFSET: usize = 0x1_4050_f83a - 0x1_4000_0000;
/// The RTTI vtable of `PlayerIns` (as combat_watch's `HIT_PLAYER_INS_VTABLE_OFFSET`).
const CRIT_PLAYER_INS_VTABLE_OFFSET: usize = 0x1_42a8_1cb0 - 0x1_4000_0000;
/// Spec 2026-12-09/05 (PORT item 162): the hit test's entry (rcx = the damage struct, rdx = the victim, r8 = the
/// attacker), a log-only probe: `mov rax,rsp`, five pushes and the frame pointer (17 bytes, no relative operand).
const CRIT_HIT_TEST_OFFSET: usize = 0x1_4044_af50 - 0x1_4000_0000;
const CRIT_HIT_TEST_PROLOGUE: [u8; 17] = [0x48, 0x8B, 0xC4, 0x55, 0x56, 0x57, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8D, 0xA8, 0x78, 0xFC, 0xFF, 0xFF];
/// The may-hit (rcx = the attacker's damage module, kept in rdi; rdx = the victim, rbx; r8 = the struct, rsi).
const CRIT_MAYHIT_OFFSET: usize = 0x1_4044_49d0 - 0x1_4000_0000;
/// Its call of the victim's vtable slot +0x1D8 (the invincibility test): `mov rax,[rbx]; lea rdx,[rsp+40h];
/// mov rcx,rbx; call [rax+1D8h]` (17 bytes, no relative operand; the jump at `0x140444A7B` lands on its first byte).
const CRIT_INVINCIBLE_OFFSET: usize = 0x1_4044_4a80 - 0x1_4000_0000;
const CRIT_INVINCIBLE_PROLOGUE: [u8; 17] = [0x48, 0x8B, 0x03, 0x48, 0x8D, 0x54, 0x24, 0x40, 0x48, 0x8B, 0xCB, 0xFF, 0x90, 0xD8, 0x01, 0x00, 0x00];
/// Right after that call (`test al,al`): an opened hit goes on with al = 0 ("not invincible").
const CRIT_INVINCIBLE_RESUME_OFFSET: usize = 0x1_4044_4a91 - 0x1_4000_0000;
/// The may-hit's frame at the call: three pushes and `sub rsp,60h` (its return address at rsp + 0x78).
const MAYHIT_RETURN_AT: usize = 0x78;
/// The hit test's normal-hit call of the may-hit, its return address (the parry, force-parry and bullet calls differ).
const CRIT_MAYHIT_NORMAL_RETURN_OFFSET: usize = 0x1_4044_b3a0 - 0x1_4000_0000;
/// The damage struct's kind (+0x34; 0x40 and up: the parry block), its +0x54 test, and its stance damage (+0x100, a
/// float the stance and toughness damage multiply by +0x244; R-b1).
const DAMAGE_KIND: usize = 0x34;
const DAMAGE_KIND54: usize = 0x54;
const DAMAGE_STANCE: usize = 0x100;
const DAMAGE_STANCE_RATE: usize = 0x244;
/// The victim's debug word (the hit test's first exit, bit 3) and the action-flag module's +0x210 (the may-hit's).
const CHR_DEBUG_FLAGS: usize = std::mem::offset_of!(ChrIns, debug_flags);
const CHR_FLAGS_1C5: usize = std::mem::offset_of!(ChrIns, chr_flags1c5);
const ACTION_210: usize = 0x210;

/// The damage module's owner `ChrIns` (the getter `0x14043D2E0` returns `[module+8]`).
const DAMAGE_OWNER: usize = 0x8;
/// The owner's module container (`ChrIns::modules`), the container's action-flag module and the word in it: the three
/// displacements of [`CRIT_GATE_PROLOGUE`] (tests tie them to the SDK's fields).
const CHR_MODULES: usize = 0x190;
const MODULE_ACTION_FLAG: usize = 0x8;
const ACTION_WORD: usize = 0x40;
/// The damage struct's byte the apply compares with 2 when bit 3 is set (2: the throw's own hit, let through).
const DAMAGE_THROW_KIND: usize = 0xd9;
const THROW_HIT: u8 = 2;
/// Spec 2026-12-09b/08: the damage struct's release byte (+0x24, above 0: the real apply ends the victim's throw when
/// +0x70 is negative) and that int (+0x70).
const DAMAGE_RELEASE: usize = 0x24;
const DAMAGE_RELEASE_TEST: usize = 0x70;
/// The opened-hit lines a session.
const HIT_NOTE_LINES_MAX: u32 = 40;
/// No game pointer is below this (a guard for every raw read in the hook).
const LOW: usize = 0x10000;

/// After the throw node last said "thrown", hits stay open this long (the get-up).
const TAIL_MS: u64 = 3_000;
/// An enemy not seen thrown or hit for this long is forgotten (its next refusal logs again).
const FORGET_MS: u64 = 30_000;
/// Info lines per session (each crit opened, each "kept invincible" note); one cap line after.
const LINES_MAX: u32 = 80;
/// The per-load census lines per session (one cap line after).
const LOAD_LINES_MAX: u32 = 40;
/// A load's census is written this long after the load ended (the enemies around the player come up).
const LOAD_SETTLE_MS: u64 = 5_000;
/// The totals line, at most this often (only when the window counted something).
const TOTALS_EVERY_MS: u64 = 60_000;
/// Chr types that are never touched: this player, phantoms (white, duelist, gray, blue), NPC summons.
const FRIENDLY: [i32; 6] = [0, 1, 2, 8, 17, 19];
const CHR_TYPE: usize = std::mem::offset_of!(ChrIns, chr_type);
const CHR_ID: usize = std::mem::offset_of!(ChrIns, character_id);
/// A character's `FieldInsHandle` (8 bytes: selector, block), and the way to its throw node's `counter_party` (the
/// handle of the other end of the pair animation: for a thrown enemy, its thrower).
const CHR_HANDLE: usize = std::mem::offset_of!(ChrIns, field_ins_handle);
const MODULE_THROW: usize = std::mem::offset_of!(ChrInsModuleContainer, throw);
const THROW_MODULE_NODE: usize = std::mem::offset_of!(CSChrThrowModule, throw_node);
const NODE_COUNTER_PARTY: usize = std::mem::offset_of!(CSThrowNode, pair_anim_node) + std::mem::offset_of!(CSPairAnimNode, counter_party);
/// The totals lines per session (one cap line after; review of item 157: the line had no cap).
const TOTALS_LINES_MAX: u32 = 60;
/// The entry's byte at +9 for a live character in 2.7.2.0 (the SDK's `chr_update_type`; 2 = inactive), research
/// 2026-12-08: every active enemy and player of the build 24 census read 4/4.
const TARGET_ACTIVE: u8 = 4;

// ---- the hook's shared state (atomics only) ----------------------------------------------------------------------

/// The game's image base (set at install).
static BASE: AtomicUsize = AtomicUsize::new(0);
/// The hook is in.
static HOOKED: AtomicBool = AtomicBool::new(false);
/// Crit co-op opens hits now (the tick: the host-synced setting and `crit_every_enemy`, in a session).
static GATE_ON: AtomicBool = AtomicBool::new(false);
/// This game's main player (`PlayerIns` address; the tick), to tell its hits from a copy's.
static MAIN: AtomicUsize = AtomicUsize::new(0);
/// Enemies seen thrown within [`TAIL_MS`] (the tick's walk; 0 = free) and each one's thrower handle (0: not read). A
/// slot keeps its enemy while it stays in the tail; a changed slot is written victim 0, thrower, victim (the hook
/// reads victim, thrower, victim and takes the pair only when both victim reads agree).
const TAIL_SLOTS: usize = 8;
static TAIL: [AtomicUsize; TAIL_SLOTS] = [const { AtomicUsize::new(0) }; TAIL_SLOTS];
static TAIL_THROWER: [AtomicU64; TAIL_SLOTS] = [const { AtomicU64::new(0) }; TAIL_SLOTS];
/// Hits opened (local, network), refusals of a player's hit with no throw seen, and owner mismatches (rax was not the
/// damage module's owner: nothing done).
static OPENED_LOCAL: AtomicU64 = AtomicU64::new(0);
static OPENED_NETWORK: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);
static MISMATCH: AtomicU64 = AtomicU64::new(0);
/// The last hits opened or refused, for the tick's lines (a ring of [`EVENTS`]; each slot's sequence number is 0 while
/// it is written and `n + 1` once event `n` is in).
const EVENTS: usize = 16;
static EVENT_NEXT: AtomicU64 = AtomicU64::new(0);
static EVENT_SEQ: [AtomicU64; EVENTS] = [const { AtomicU64::new(0) }; EVENTS];
static EVENT_VICTIM: [AtomicUsize; EVENTS] = [const { AtomicUsize::new(0) }; EVENTS];
static EVENT_IDS: [AtomicU64; EVENTS] = [const { AtomicU64::new(0) }; EVENTS];
static EVENT_BITS: [AtomicU64; EVENTS] = [const { AtomicU64::new(0) }; EVENTS];
/// Spec 2026-12-09/05: live switches `crit_thrown_hits` (decisions 1-3) and `crit_stance_kept` (decision 4), the tick's.
static THROWN_ON: AtomicBool = AtomicBool::new(false);
static STANCE_ON: AtomicBool = AtomicBool::new(false);
/// Decision 2's copy view: the players of this game whose throw node says thrower (3/5) in a crit whose window is open
/// (the tick; 0 = free).
const THROWER_SLOTS: usize = 6;
static THROWERS: [AtomicUsize; THROWER_SLOTS] = [const { AtomicUsize::new(0) }; THROWER_SLOTS];
/// Decision 2's totals: a player's hit on an enemy in its window whose attacker was the thrower by handle, by the copy
/// view, or neither.
static THROWER_COUNTS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];
/// Decision 4: opened hits whose stance damage was zeroed.
static STANCE_ZEROED: AtomicU64 = AtomicU64::new(0);
/// Spec 2026-12-09b/08: live switch `crit_hit_no_release` (the tick's), and opened hits whose release byte was set to 0.
static NO_RELEASE_ON: AtomicBool = AtomicBool::new(false);
static RELEASE_KEPT: AtomicU64 = AtomicU64::new(0);
/// The per-crit probe (decision 1's lines): a slot per enemy in a crit (claimed by a hook with a compare-exchange,
/// freed by the tick at the window's end), its hit-test calls by a non-thrower player, their predicted exits, the
/// invincibility tests the hook answered, the slot-7 hits while thrown, the hits opened, and the stance damage those
/// hits carried and took (hundredths).
const PROBE_SLOTS: usize = 8;
static PROBE_VICTIM: [AtomicUsize; PROBE_SLOTS] = [const { AtomicUsize::new(0) }; PROBE_SLOTS];
static PROBE_CALLS: [AtomicU32; PROBE_SLOTS] = [const { AtomicU32::new(0) }; PROBE_SLOTS];
static PROBE_EXITS: [[AtomicU32; HitExit::COUNT]; PROBE_SLOTS] = [const { [const { AtomicU32::new(0) }; HitExit::COUNT] }; PROBE_SLOTS];
static PROBE_PASSED: [AtomicU32; PROBE_SLOTS] = [const { AtomicU32::new(0) }; PROBE_SLOTS];
static PROBE_SLOT7: [AtomicU32; PROBE_SLOTS] = [const { AtomicU32::new(0) }; PROBE_SLOTS];
static PROBE_OPENED: [AtomicU32; PROBE_SLOTS] = [const { AtomicU32::new(0) }; PROBE_SLOTS];
static PROBE_CARRIED: [AtomicU32; PROBE_SLOTS] = [const { AtomicU32::new(0) }; PROBE_SLOTS];
static PROBE_TOOK: [AtomicU32; PROBE_SLOTS] = [const { AtomicU32::new(0) }; PROBE_SLOTS];

/// What the hook does with one hit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Gate {
    /// The game's own loads and answer.
    Pass,
    /// Bit 3 cleared in rcx: the hit lands.
    Open,
    /// The game's own answer (refused), counted: a player's hit on an enemy whose flag is up with no throw seen.
    Refuse,
}

/// The hit gate's decision (pure). `throw` is the victim's throw node state, `in_tail` whether the frame walk saw it
/// thrown within [`TAIL_MS`], `by_thrower` whether the attacker is the character that threw it (its handle is the
/// victim's `counter_party`): the thrower's own hits keep the vanilla answer (review of item 157).
#[allow(clippy::too_many_arguments)]
fn gate_verdict(
    word: u64,
    throw_hit: bool,
    attacker_player: bool,
    victim_player: bool,
    victim_type: i32,
    throw: u8,
    in_tail: bool,
    by_thrower: bool,
) -> Gate {
    if word & FLAG_BIT == 0 || word & THROW_ATTACKER_BIT != 0 || throw_hit {
        return Gate::Pass;
    }
    if !attacker_player || victim_player || FRIENDLY.contains(&victim_type) || by_thrower {
        return Gate::Pass;
    }
    if matches!(throw, 4 | 6) || in_tail { Gate::Open } else { Gate::Refuse }
}

/// Whether a `FieldInsHandle` read as one word names something (pure): not 0, selector not `u32::MAX` (the SDK's
/// `is_empty`).
fn handle_known(h: u64) -> bool {
    h != 0 && h as u32 != u32::MAX
}

/// Whether the apply was called by the 0x0F receive (pure): `ret` is the apply's return address as an image offset.
fn network_call(ret: usize) -> bool {
    ret == CRIT_NETWORK_RETURN_OFFSET
}

/// One hit the hook opened or refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct Event {
    victim: usize,
    cid: u32,
    chr_type: i32,
    throw: u8,
    network: bool,
    own: bool,
    opened: bool,
    /// Spec 2026-12-09b/08: the damage struct's bytes the real apply's release path reads.
    hit: HitBytes,
}

/// The damage struct's +0x24 (the release byte), +0x70 and +0xD9 as the gate read them, and whether the release byte is
/// kept at 0 for this hit (`crit_hit_no_release`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct HitBytes {
    b24: i8,
    k70: i32,
    d9: u8,
    kept: bool,
}

/// An event's two words (pure): the ids (cid, chr type) and the bits (throw state, network, own, opened, release kept;
/// +0x24 at 16, +0xD9 at 24, +0x70 at 32).
fn pack_event(e: &Event) -> (u64, u64) {
    let ids = u64::from(e.cid) | (u64::from(e.chr_type as u32) << 32);
    let bits = u64::from(e.throw)
        | (u64::from(e.network) << 8)
        | (u64::from(e.own) << 9)
        | (u64::from(e.opened) << 10)
        | (u64::from(e.hit.kept) << 11)
        | (u64::from(e.hit.b24 as u8) << 16)
        | (u64::from(e.hit.d9) << 24)
        | (u64::from(e.hit.k70 as u32) << 32);
    (ids, bits)
}

/// The event back from its words (pure).
fn unpack_event(victim: usize, ids: u64, bits: u64) -> Event {
    Event {
        victim,
        cid: ids as u32,
        chr_type: (ids >> 32) as u32 as i32,
        throw: bits as u8,
        network: bits & (1 << 8) != 0,
        own: bits & (1 << 9) != 0,
        opened: bits & (1 << 10) != 0,
        hit: HitBytes { b24: (bits >> 16) as u8 as i8, k70: (bits >> 32) as u32 as i32, d9: (bits >> 24) as u8, kept: bits & (1 << 11) != 0 },
    }
}

/// Put an event in the ring (the hook; atomics only).
fn record(e: &Event) {
    let n = EVENT_NEXT.fetch_add(1, Ordering::Relaxed);
    let i = (n % EVENTS as u64) as usize;
    let (ids, bits) = pack_event(e);
    EVENT_SEQ[i].store(0, Ordering::Relaxed);
    fence(Ordering::Release);
    EVENT_VICTIM[i].store(e.victim, Ordering::Relaxed);
    EVENT_IDS[i].store(ids, Ordering::Relaxed);
    EVENT_BITS[i].store(bits, Ordering::Relaxed);
    EVENT_SEQ[i].store(n + 1, Ordering::Release);
}

/// Event `n` from the ring, if it is whole and not yet overwritten (the tick).
fn read_event(n: u64) -> Option<Event> {
    let i = (n % EVENTS as u64) as usize;
    if EVENT_SEQ[i].load(Ordering::Acquire) != n + 1 {
        return None;
    }
    let victim = EVENT_VICTIM[i].load(Ordering::Relaxed);
    let ids = EVENT_IDS[i].load(Ordering::Relaxed);
    let bits = EVENT_BITS[i].load(Ordering::Relaxed);
    fence(Ordering::Acquire);
    (EVENT_SEQ[i].load(Ordering::Relaxed) == n + 1).then(|| unpack_event(victim, ids, bits))
}

/// A guarded raw read: nothing below [`LOW`] is read (default instead).
fn peek<T: Copy + Default>(addr: usize) -> T {
    if addr < LOW {
        return T::default();
    }
    // SAFETY: the hook reads only the victim (the damage module's owner the game itself just loaded), its modules, the
    // attacker object the game passed, and the damage struct, all live for the apply that is running; the tick reads
    // the same fields of entries at 4/4. Plain-data reads, alignment not assumed.
    unsafe { (addr as *const T).read_unaligned() }
}

/// Whether the walk saw the victim thrown within [`TAIL_MS`], and its thrower's handle then (0: not read).
fn tail_of(victim: usize) -> Option<u64> {
    for (slot, thrower) in TAIL.iter().zip(&TAIL_THROWER) {
        if slot.load(Ordering::Acquire) != victim {
            continue;
        }
        let t = thrower.load(Ordering::Relaxed);
        fence(Ordering::Acquire);
        if slot.load(Ordering::Relaxed) == victim {
            return Some(t);
        }
    }
    None
}

/// The tick's write of one changed tail slot (victim 0, thrower, victim; see [`TAIL`]).
fn put_tail(i: usize, victim: usize, thrower: u64) {
    TAIL[i].store(0, Ordering::Relaxed);
    fence(Ordering::Release);
    TAIL_THROWER[i].store(thrower, Ordering::Relaxed);
    TAIL[i].store(victim, Ordering::Release);
}

/// The victim's thrower: its throw node's `counter_party` handle (0 when not read or empty). Guarded raw reads.
fn thrower_of(chr: usize) -> u64 {
    let modules = peek::<usize>(chr + CHR_MODULES);
    let module = peek::<usize>(modules + MODULE_THROW);
    let node = peek::<usize>(module + THROW_MODULE_NODE);
    if modules < LOW || module < LOW || node < LOW {
        return 0;
    }
    let h = peek::<u64>(node + NODE_COUNTER_PARTY);
    if handle_known(h) { h } else { 0 }
}

/// The probe slot of an enemy in a crit (`claim`: take a free one; atomics only).
fn probe_slot(victim: usize, claim: bool) -> Option<usize> {
    if victim < LOW {
        return None;
    }
    if let Some(i) = PROBE_VICTIM.iter().position(|v| v.load(Ordering::Acquire) == victim) {
        return Some(i);
    }
    if !claim {
        return None;
    }
    PROBE_VICTIM.iter().position(|v| v.compare_exchange(0, victim, Ordering::AcqRel, Ordering::Relaxed).is_ok())
}

/// A stance value in hundredths for the probe's sums (pure; negative and non-finite read as 0).
fn hundredths(v: f32) -> u32 {
    if v.is_finite() && v > 0.0 { (v * 100.0).min(u32::MAX as f32 / 2.0) as u32 } else { 0 }
}

/// Who the attacker is to the thrown enemy (decision 2).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ThrowerIs {
    /// Its handle is the enemy's thrower (`counter_party`, live while thrown, else as the walk kept it).
    Handle,
    /// A player whose own throw node says thrower in this crit (the copy view; with `crit_thrown_hits`).
    View,
    /// Neither: another player.
    Other,
}

/// The thrower class (pure): the handle first, then the copy view (only with `crit_thrown_hits`, build 25 otherwise).
fn thrower_is(handle_match: bool, view_on: bool, in_view: bool) -> ThrowerIs {
    if handle_match {
        ThrowerIs::Handle
    } else if view_on && in_view {
        ThrowerIs::View
    } else {
        ThrowerIs::Other
    }
}

/// [`thrower_is`] for a hit (guarded raw reads and atomics).
fn thrower_of_hit(victim: usize, attacker: usize, throw: u8, tail: Option<u64>) -> ThrowerIs {
    let live = if matches!(throw, 4 | 6) { thrower_of(victim) } else { 0 };
    let thrower = if handle_known(live) { live } else { tail.unwrap_or(0) };
    let handle_match = handle_known(thrower) && peek::<u64>(attacker + CHR_HANDLE) == thrower;
    let in_view = attacker >= LOW && THROWERS.iter().any(|t| t.load(Ordering::Relaxed) == attacker);
    thrower_is(handle_match, THROWN_ON.load(Ordering::Relaxed), in_view)
}

/// The hit test's entry (log only, spec 2026-12-09/05's probe): a non-thrower player's hit on a thrown enemy is counted
/// with the first test that would refuse it. Atomics and guarded reads only.
fn hit_test_probe(r: &Registers) {
    if !GATE_ON.load(Ordering::Relaxed) {
        return;
    }
    let base = BASE.load(Ordering::Relaxed);
    let (dmg, victim, attacker) = (r.rcx as usize, r.rdx as usize, r.r8 as usize);
    if base == 0 || dmg < LOW || victim < LOW || attacker < LOW {
        return;
    }
    let player = base + CRIT_PLAYER_INS_VTABLE_OFFSET;
    if peek::<usize>(attacker) != player || peek::<usize>(victim) == player || FRIENDLY.contains(&peek::<i32>(victim + CHR_TYPE)) {
        return;
    }
    let throw = crate::claim_watch::throw_of(victim);
    if !matches!(throw, 4 | 6) || thrower_of_hit(victim, attacker, throw, tail_of(victim)) != ThrowerIs::Other {
        return;
    }
    let Some(i) = probe_slot(victim, true) else { return };
    PROBE_CALLS[i].fetch_add(1, Ordering::Relaxed);
    let modules = peek::<usize>(victim + CHR_MODULES);
    let flags = peek::<usize>(modules + MODULE_ACTION_FLAG);
    let exit = unseamless_core::combat::hit_exit(
        peek::<u32>(victim + CHR_DEBUG_FLAGS),
        peek::<u32>(dmg + DAMAGE_KIND54),
        peek::<i32>(dmg + DAMAGE_KIND),
        if flags >= LOW { peek::<u64>(flags + ACTION_WORD) } else { 0 },
        peek::<u8>(victim + CHR_FLAGS_1C5),
        if flags >= LOW { peek::<u8>(flags + ACTION_210) } else { 0 },
    );
    PROBE_EXITS[i][exit.index()].fetch_add(1, Ordering::Relaxed);
}

/// The hook's body at [`CRIT_INVINCIBLE_OFFSET`] (decision 1): `ori` runs the game's own invincibility test; an allowed
/// hit skips it with al = 0 and goes on after the call.
fn invincible_gate(r: &mut Registers, ori: usize) -> usize {
    if !GATE_ON.load(Ordering::Relaxed) || !THROWN_ON.load(Ordering::Relaxed) || r.rsp == 0 {
        return ori;
    }
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 {
        return ori;
    }
    let normal_hit = peek::<usize>(r.rsp as usize + MAYHIT_RETURN_AT).wrapping_sub(base) == CRIT_MAYHIT_NORMAL_RETURN_OFFSET;
    let victim = r.rbx as usize;
    let attacker = peek::<usize>(r.rdi as usize + DAMAGE_OWNER);
    if !normal_hit || victim < LOW || attacker < LOW {
        return ori;
    }
    let player = base + CRIT_PLAYER_INS_VTABLE_OFFSET;
    let throw = crate::claim_watch::throw_of(victim);
    let view = ThrownHit {
        gate_on: true,
        switch_on: true,
        normal_hit,
        attacker_player: peek::<usize>(attacker) == player,
        by_thrower: matches!(throw, 4 | 6) && thrower_of_hit(victim, attacker, throw, tail_of(victim)) != ThrowerIs::Other,
        victim_player: peek::<usize>(victim) == player,
        victim_friendly: FRIENDLY.contains(&peek::<i32>(victim + CHR_TYPE)),
        throw,
    };
    if !unseamless_core::combat::thrown_hit_allowed(view) {
        return ori;
    }
    if let Some(i) = probe_slot(victim, true) {
        PROBE_PASSED[i].fetch_add(1, Ordering::Relaxed);
    }
    // The test's answer in al: not invincible.
    r.rax = 0;
    base + CRIT_INVINCIBLE_RESUME_OFFSET
}

/// The hook's body at [`CRIT_GATE_OFFSET`]: `ori` runs the game's own three loads and goes on after them.
/// The hook's body at [`CRIT_GATE_OFFSET`]: `ori` runs the game's own three loads and goes on after them.
fn gate(r: &mut Registers, ori: usize) -> usize {
    if !GATE_ON.load(Ordering::Relaxed) {
        return ori;
    }
    let base = BASE.load(Ordering::Relaxed);
    let victim = r.rax as usize;
    if victim < LOW || peek::<usize>(r.rdi as usize + DAMAGE_OWNER) != victim {
        MISMATCH.fetch_add(1, Ordering::Relaxed);
        return ori;
    }
    let modules = peek::<usize>(victim + CHR_MODULES);
    let flags = peek::<usize>(modules + MODULE_ACTION_FLAG);
    if modules < LOW || flags < LOW || base == 0 {
        return ori;
    }
    let word = peek::<u64>(flags + ACTION_WORD);
    if word & FLAG_BIT == 0 {
        return ori;
    }
    let throw_hit = peek::<u8>(r.rbx as usize + DAMAGE_THROW_KIND) == THROW_HIT;
    let attacker = r.rsi as usize;
    let player_vtable = base + CRIT_PLAYER_INS_VTABLE_OFFSET;
    let attacker_player = peek::<usize>(attacker) == player_vtable;
    let victim_player = peek::<usize>(victim) == player_vtable;
    let chr_type = peek::<i32>(victim + CHR_TYPE);
    let throw = crate::claim_watch::throw_of(victim);
    let tail = tail_of(victim);
    // The thrower: live while thrown, else as the walk kept it for the get-up; spec 2026-12-09/05 decision 2: else the
    // copy view (a player of this game throwing in this crit).
    let who = thrower_of_hit(victim, attacker, throw, tail);
    let by_thrower = who != ThrowerIs::Other;
    if attacker_player && !victim_player && (matches!(throw, 4 | 6) || tail.is_some()) {
        let at = match who {
            ThrowerIs::Handle => 0,
            ThrowerIs::View => 1,
            ThrowerIs::Other => 2,
        };
        THROWER_COUNTS[at].fetch_add(1, Ordering::Relaxed);
    }
    let verdict = gate_verdict(word, throw_hit, attacker_player, victim_player, chr_type, throw, tail.is_some(), by_thrower);
    if verdict == Gate::Pass {
        return ori;
    }
    let ret = if r.rsp != 0 { peek::<usize>(r.rsp as usize + APPLY_RETURN_AT).wrapping_sub(base) } else { 0 };
    let network = network_call(ret);
    let dmg = r.rbx as usize;
    // Spec 2026-12-09b/08 decision 1: an opened hit on a thrown enemy keeps the release byte at 0.
    let release_kept = unseamless_core::combat::release_byte_kept(NO_RELEASE_ON.load(Ordering::Relaxed), verdict == Gate::Open, throw);
    let hit = HitBytes {
        b24: peek::<i8>(dmg + DAMAGE_RELEASE),
        k70: peek::<i32>(dmg + DAMAGE_RELEASE_TEST),
        d9: peek::<u8>(dmg + DAMAGE_THROW_KIND),
        kept: release_kept,
    };
    let event = Event {
        victim,
        cid: peek::<u32>(victim + CHR_ID),
        chr_type,
        throw,
        network,
        own: attacker == MAIN.load(Ordering::Relaxed),
        opened: verdict == Gate::Open,
        hit,
    };
    record(&event);
    if verdict == Gate::Refuse {
        REFUSED.fetch_add(1, Ordering::Relaxed);
        return ori;
    }
    let opened = if network { &OPENED_NETWORK } else { &OPENED_LOCAL };
    opened.fetch_add(1, Ordering::Relaxed);
    // Spec 2026-12-09/05 decision 4: the opened hit's stance damage (struct +0x100, which the stance and toughness
    // damage multiply by +0x244) is zeroed in this apply's struct; its HP damage is untouched.
    let carried = peek::<f32>(dmg + DAMAGE_STANCE) * peek::<f32>(dmg + DAMAGE_STANCE_RATE);
    let kept = STANCE_ON.load(Ordering::Relaxed) && dmg >= LOW;
    if kept {
        // SAFETY: the damage struct the game passed to the apply that is running (read above through the same guard); a
        // plain f32 store into it before the apply reads it.
        unsafe { ((dmg + DAMAGE_STANCE) as *mut f32).write_unaligned(0.0) };
        STANCE_ZEROED.fetch_add(1, Ordering::Relaxed);
    }
    if release_kept && dmg >= LOW && hit.b24 > 0 {
        // SAFETY: the same damage struct (guarded above); a one-byte store the real apply reads after this gate.
        unsafe { ((dmg + DAMAGE_RELEASE) as *mut u8).write_volatile(0) };
        RELEASE_KEPT.fetch_add(1, Ordering::Relaxed);
    }
    if let Some(i) = probe_slot(victim, true) {
        PROBE_OPENED[i].fetch_add(1, Ordering::Relaxed);
        if matches!(throw, 4 | 6) {
            PROBE_SLOT7[i].fetch_add(1, Ordering::Relaxed);
        }
        PROBE_CARRIED[i].fetch_add(hundredths(carried), Ordering::Relaxed);
        PROBE_TOOK[i].fetch_add(hundredths(unseamless_core::combat::opened_stance(carried, kept)), Ordering::Relaxed);
    }
    // The three loads' results, bit 3 cleared in the register only.
    r.rax = flags as u64;
    r.rcx = word & !FLAG_BIT;
    base + CRIT_GATE_RESUME_OFFSET
}

/// Hook the damage apply's crit gate (from `solo_rules::install`, with the other game hooks). Always placed when the
/// bytes read as charted; the frame tick's [`GATE_ON`] decides whether it opens anything.
pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    let site = base + CRIT_GATE_OFFSET;
    // The apply's frame too: the gate reads the apply's return address through it.
    if !crate::patch::code_matches(site, &CRIT_GATE_PROLOGUE) || !crate::patch::code_matches(base + CRIT_APPLY_OFFSET, &CRIT_APPLY_PROLOGUE) {
        log::warn!("crit co-op: the damage apply's crit gate reads differently at {site:#x} - not hooked (crits stay vanilla in every set)");
        return;
    }
    let body = move |regs: *mut Registers, ori: usize| -> usize {
        // SAFETY: ilhook hands the saved registers of this very call; nothing else holds them.
        let Some(r) = (unsafe { regs.as_mut() }) else { return ori };
        catch_unwind(AssertUnwindSafe(|| gate(r, ori))).unwrap_or(ori)
    };
    // SAFETY: byte-checked straight-line loads with no relative operand and no jump into them; the body either returns
    // the moved original or sets rax and rcx exactly as the loads would (bit 3 cleared) and resumes after them.
    match unsafe { crate::hook::place_jmp("crit_coop: the damage apply's crit gate", site, body, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            HOOKED.store(true, Ordering::Relaxed);
            log::info!(
                "crit co-op: the damage apply's crit gate hooked at {site:#x} (another player's hit on an enemy in its crit lands; resume {:#x})",
                base + CRIT_GATE_RESUME_OFFSET
            );
        }
        Err(e) => log::warn!("crit co-op: the crit gate hook failed at {site:#x}: {e:?} - crits stay vanilla"),
    }
    install_thrown(base);
}

/// Spec 2026-12-09/05 (PORT item 162): the may-hit's invincibility call (decision 1, live switch `crit_thrown_hits`) and
/// the hit test's entry probe. Each placed when its bytes read as charted; the tick's atomics decide what they do.
fn install_thrown(base: usize) {
    let site = base + CRIT_INVINCIBLE_OFFSET;
    if crate::patch::code_matches(site, &CRIT_INVINCIBLE_PROLOGUE) {
        let body = move |regs: *mut Registers, ori: usize| -> usize {
            // SAFETY: ilhook hands the saved registers of this very call; nothing else holds them.
            let Some(r) = (unsafe { regs.as_mut() }) else { return ori };
            catch_unwind(AssertUnwindSafe(|| invincible_gate(r, ori))).unwrap_or(ori)
        };
        // SAFETY: byte-checked straight-line instructions with no relative operand and no jump into them (the jump at
        // 0x140444A7B lands on the first byte); the body returns the moved original, or sets al = 0 as the call's answer
        // and resumes right after the call (the volatile registers are the call's to clobber).
        match unsafe { crate::hook::place_jmp("crit_coop: the may-hit's invincibility test", site, body, CallbackOption::None, HookFlags::empty()) } {
            Ok(h) => {
                std::mem::forget(h);
                log::info!(
                    "crit co-op: the may-hit's invincibility test hooked at {site:#x} in the may-hit {:#x} (another player's hit on a thrown enemy goes on to the hit; crit_thrown_hits)",
                    base + CRIT_MAYHIT_OFFSET
                );
            }
            Err(e) => log::warn!("crit co-op: the invincibility test hook failed at {site:#x}: {e:?} - hits while thrown stay build 25's"),
        }
    } else {
        log::warn!("crit co-op: the may-hit's invincibility call reads differently at {site:#x} - not hooked (hits while thrown stay build 25's)");
    }
    let site = base + CRIT_HIT_TEST_OFFSET;
    if !crate::patch::code_matches(site, &CRIT_HIT_TEST_PROLOGUE) {
        log::warn!("crit co-op: the hit test reads differently at {site:#x} - its crit probe is not placed");
        return;
    }
    let body = |regs: *mut Registers| {
        // SAFETY: ilhook's saved registers of this call (read only).
        if let Some(r) = unsafe { regs.as_ref() } {
            let _ = catch_unwind(AssertUnwindSafe(|| hit_test_probe(r)));
        }
    };
    // SAFETY: a byte-checked function entry (no relative operand); the callback only reads and counts in atomics.
    let probe = unsafe { crate::hook::place_jmp_back("crit_coop: the hit test's crit probe", site, body, CallbackOption::None, HookFlags::empty()) };
    match probe {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("crit co-op: the hit test's crit probe at {site:#x} (counts a non-thrower's hits on a thrown enemy)");
        }
        Err(e) => log::warn!("crit co-op: the hit test probe failed at {site:#x}: {e:?}"),
    }
}

// ---- the frame tick's pure helpers -----------------------------------------------------------------------------

/// Whether a walked entry is live (pure): status 4 and target 4 in 2.7.2.0.
fn walked(status: u8, target: u8) -> bool {
    status == STATUS_ACTIVE && target == TARGET_ACTIVE
}

/// The tail table's wanted entries (pure): `(enemy, thrown at, thrower)` thrown within [`TAIL_MS`], most recent first,
/// at most [`TAIL_SLOTS`], as `(enemy, thrower)`.
fn tail_list(thrown: &[(usize, u64, u64)], now: u64) -> Vec<(usize, u64)> {
    let mut recent: Vec<(usize, u64, u64)> = thrown.iter().copied().filter(|(_, t, _)| now.saturating_sub(*t) <= TAIL_MS).collect();
    recent.sort_by_key(|(_, t, _)| std::cmp::Reverse(*t));
    recent.into_iter().take(TAIL_SLOTS).map(|(addr, _, thrower)| (addr, thrower)).collect()
}

/// The tail table's slots after a frame (pure): an entry still wanted with the same thrower keeps its slot, the rest
/// fill the freed ones in order (so the hook never sees a kept enemy move).
fn tail_slots(current: &[(usize, u64); TAIL_SLOTS], wanted: &[(usize, u64)]) -> [(usize, u64); TAIL_SLOTS] {
    let mut out = [(0usize, 0u64); TAIL_SLOTS];
    for (slot, cur) in out.iter_mut().zip(current) {
        if cur.0 != 0 && wanted.contains(cur) {
            *slot = *cur;
        }
    }
    for w in wanted.iter().take(TAIL_SLOTS) {
        if out.contains(w) {
            continue;
        }
        if let Some(free) = out.iter_mut().find(|s| s.0 == 0) {
            *free = *w;
        }
    }
    out
}

/// How a hit was in the crit, for its line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum How {
    /// The throw node's state at the hit.
    Throw(u8),
    /// The get-up: ms since the walk last saw it thrown (None: not seen by the walk).
    GetUp(Option<u64>),
}

fn who(own: bool) -> &'static str {
    if own { "own player" } else { "player copy" }
}

fn path(network: bool) -> &'static str {
    if network { "network" } else { "local" }
}

/// The line of a crit's first opened hit (pure).
fn opened_text(e: &Event, how: How, opened: u64) -> String {
    let how = match how {
        How::Throw(s) => format!("throw state {s}"),
        How::GetUp(Some(ms)) => format!("get-up {ms} ms after"),
        How::GetUp(None) => "get-up, time not seen".to_string(),
    };
    format!(
        "crit co-op: enemy cid {} (chr type {}) took a hit from {} during its crit ({} apply; {how}; {opened} hits opened)",
        e.cid,
        e.chr_type,
        who(e.own),
        path(e.network)
    )
}

/// The line of a refusal (pure).
fn refused_text(e: &Event) -> String {
    format!(
        "crit co-op: enemy cid {} (chr type {}) kept its vanilla invincibility: a hit from {} was refused with no throw seen ({} apply; throw state {})",
        e.cid,
        e.chr_type,
        who(e.own),
        path(e.network),
        e.throw
    )
}

/// The census line of a load (pure).
fn load_text(load: u32, live: u32, other: u32) -> String {
    format!("crit co-op: load {load}: {live} enemies live at status 4 / target 4 in the walked sets ({other} entries at any other status)")
}

/// Whether a load's census is due (pure): a load not yet written, over, and settled for [`LOAD_SETTLE_MS`].
fn load_due(written: u32, loads: u32, settled_since: Option<u64>, now: u64) -> bool {
    loads != written && settled_since.is_some_and(|t| now.saturating_sub(t) >= LOAD_SETTLE_MS)
}

/// The totals line (pure): `None` when the window counted nothing.
fn totals_text(window: [u64; 4], total: [u64; 4], lost: u64) -> Option<String> {
    if window.iter().all(|n| *n == 0) {
        return None;
    }
    Some(format!(
        "crit co-op: in the last 60 s {} hits opened local, {} network, {} refused (no throw seen), {} owner mismatches; since start {} local, {} network, {} refused, {} mismatches; {lost} hit notes lost",
        window[0], window[1], window[2], window[3], total[0], total[1], total[2], total[3]
    ))
}

/// One enemy as the walk and the lines know it (keyed by its `ChrIns` address).
#[derive(Default)]
struct Seen {
    /// Last time its throw node said "thrown" (4/6).
    thrown_ms: Option<u64>,
    /// Its thrower's handle as last read while thrown (0: not read).
    thrower: u64,
    /// This crit's opened line was written (reset when it is thrown again).
    open_logged: bool,
    /// The "kept invincible" line was written for this enemy.
    refused_logged: bool,
    /// Last time it was seen thrown or hit.
    last_ms: u64,
    /// Spec 2026-12-09/05: its crit window is open (decision 3), when this crit's throw began and its get-up came, its
    /// cid, and its stance (`sa_durability`) at the throw and at the get-up (R-b2).
    window: bool,
    throw_start_ms: Option<u64>,
    getup_ms: Option<u64>,
    cid: u32,
    stance_at: [Option<f32>; 2],
}

/// The tail table's wanted entries with the window rule (pure, decision 3): `(enemy, throw start, thrower)` of the
/// enemies whose window is open, the most recent throw first, at most [`TAIL_SLOTS`], as `(enemy, thrower)`.
fn window_list(open: &[(usize, u64, u64)]) -> Vec<(usize, u64)> {
    let mut v = open.to_vec();
    v.sort_by_key(|(_, t, _)| std::cmp::Reverse(*t));
    v.into_iter().take(TAIL_SLOTS).map(|(a, _, thrower)| (a, thrower)).collect()
}

/// One crit's probe counts (the hooks' slot, read and reset at its window's end).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct CritCounts {
    calls: u32,
    exits: [u32; HitExit::COUNT],
    passed: u32,
    slot7: u32,
    opened: u32,
    carried: f32,
    took: f32,
}

/// The per-crit hit line (pure): `n = 0` says the filter is before the hit test.
fn crit_hits_text(cid: u32, thrown_ms: Option<u64>, c: &CritCounts) -> String {
    let exits: Vec<String> = c.exits.iter().enumerate().filter(|(_, n)| **n > 0).map(|(i, n)| format!("{} {n}", HitExit::words_at(i))).collect();
    let exits = if exits.is_empty() { "-".to_string() } else { exits.join(", ") };
    let thrown = thrown_ms.map_or_else(|| "?".to_string(), |ms| ms.to_string());
    // Spec 2026-12-09b/08 decision 3: n = 0 means nobody else swung (build 26 showed every swing reaches the hit test).
    let filter = if c.calls == 0 { " (nobody else swung)" } else { "" };
    format!(
        "crit co-op: enemy cid {cid} get-up after {thrown} ms: hit-test calls by non-thrower {}{filter}, exits by {exits}, invincibility test answered {}, slot-7 hits {}",
        c.calls, c.passed, c.slot7
    )
}

/// Spec 2026-12-09b/08: one opened hit, followed over the next two frames of the tick's walk.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct HitNote {
    victim: usize,
    cid: u32,
    hit: HitBytes,
    /// The throw state at the hit, a frame later, and the enemy's animation then and the frame after.
    throw: u8,
    throw_after: Option<u8>,
    anim: Option<i32>,
    anim_after: Option<i32>,
    /// Frames the note has waited.
    age: u8,
}

/// The opened-hit line (pure).
fn hit_note_text(n: &HitNote) -> String {
    let opt = |v: Option<i32>| v.map_or_else(|| "?".to_string(), |v| v.to_string());
    let release = match (n.hit.kept, n.hit.b24 > 0) {
        (true, true) => "kept 0".to_string(),
        (true, false) => format!("kept 0 (it read {}: nothing written)", n.hit.b24),
        (false, _) => "left".to_string(),
    };
    format!(
        "crit co-op: opened hit on cid {}: struct +0x24 {} +0x70 {} +0xD9 {}; throw state {} -> {} one frame later, animation {} -> {}; release byte {release}",
        n.cid,
        n.hit.b24,
        n.hit.k70,
        n.hit.d9,
        n.throw,
        n.throw_after.map_or_else(|| "?".to_string(), |s| s.to_string()),
        opt(n.anim),
        opt(n.anim_after)
    )
}

/// The per-crit stance line (pure, R-b2): the stance at the throw, the get-up and the window's end; what the opened
/// hits carried and took.
fn crit_stance_text(cid: u32, stance: [Option<f32>; 3], c: &CritCounts, kept: bool) -> String {
    let s = |v: Option<f32>| v.map_or_else(|| "?".to_string(), |v| format!("{v:.1}"));
    format!(
        "crit co-op: enemy cid {cid} stance {} -> {} -> {}; {} opened hits took {:.1} (carried {:.1}, {})",
        s(stance[0]),
        s(stance[1]),
        s(stance[2]),
        c.opened,
        c.took,
        c.carried,
        if kept { "zeroed: crit_stance_kept" } else { "kept: crit_stance_kept off" }
    )
}

/// Read and reset probe slot `i`'s counts, then free it (the tick).
fn take_counts(i: usize) -> CritCounts {
    let get = |a: &AtomicU32| a.swap(0, Ordering::Relaxed);
    let c = CritCounts {
        calls: get(&PROBE_CALLS[i]),
        exits: std::array::from_fn(|k| get(&PROBE_EXITS[i][k])),
        passed: get(&PROBE_PASSED[i]),
        slot7: get(&PROBE_SLOT7[i]),
        opened: get(&PROBE_OPENED[i]),
        carried: get(&PROBE_CARRIED[i]) as f32 / 100.0,
        took: get(&PROBE_TOOK[i]) as f32 / 100.0,
    };
    PROBE_VICTIM[i].store(0, Ordering::Release);
    c
}

/// Per-crit lines a session (two a crit), then one cap line.
const CRIT_PROBE_LINES_MAX: u32 = 60;
/// A probe slot claimed by a hook for an enemy whose window the tick never saw open is freed after this many frames.
const SLOT_STRAY_FRAMES: u32 = 120;

/// One character's throw node as the probe last saw it (keyed by its `ChrIns` address).
#[derive(Default)]
struct Probe {
    was_thrown: bool,
    last_ms: u64,
}

/// A crit stage the probe writes a line for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    Thrown,
    GetUp,
}

impl Stage {
    fn words(self) -> &'static str {
        match self {
            Stage::Thrown => "thrown",
            Stage::GetUp => "the get-up",
        }
    }
}

/// The stage a frame shows for one character (pure): its node turned thrown, or left thrown.
fn stage_of(was_thrown: bool, thrown_now: bool) -> Option<Stage> {
    match (was_thrown, thrown_now) {
        (false, true) => Some(Stage::Thrown),
        (true, false) => Some(Stage::GetUp),
        _ => None,
    }
}

/// Who threw the enemy, as this game reads its throw node's `counter_party` (review of item 157).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Thrower {
    Own,
    Copy,
    NotPlayer,
    Unread,
}

impl Thrower {
    /// The thrower's class (pure): its handle against this player's and the other players' in this game.
    fn of(handle: u64, main: u64, players: &[u64]) -> Self {
        if !handle_known(handle) {
            Thrower::Unread
        } else if handle == main {
            Thrower::Own
        } else if players.contains(&handle) {
            Thrower::Copy
        } else {
            Thrower::NotPlayer
        }
    }

    fn words(self) -> &'static str {
        match self {
            Thrower::Own => "own player",
            Thrower::Copy => "a player copy",
            Thrower::NotPlayer => "not a player",
            Thrower::Unread => "not read (every player's hit opens)",
        }
    }
}

/// What the hit gate does in a stage (pure).
fn gate_text(stage: Stage, hooked: bool, in_session: bool, thrower: Thrower) -> String {
    match (hooked, in_session, stage) {
        (false, _, _) => "the hit gate is not hooked: hits stay vanilla".to_string(),
        (true, false, _) => "no session: hits stay vanilla".to_string(),
        (true, true, Stage::Thrown) => format!("the hit gate opens the other players' hits (thrower {})", thrower.words()),
        (true, true, Stage::GetUp) => format!("the hit gate keeps the other players' hits open {TAIL_MS} ms"),
    }
}

/// Where the probe found a character (review of spec 2026-12-08/14: the real `WorldChrMan::chr_sets` index, so a line
/// names a set that can be looked up).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SetAt {
    OpenField,
    ChrSets(usize),
}

/// The character set's words (pure).
fn set_text(set: SetAt) -> String {
    match set {
        SetAt::OpenField => "open field".to_string(),
        SetAt::ChrSets(i) => format!("chr_sets[{i}]"),
    }
}

/// The probe's budget scope after a frame (pure; review of spec 2026-12-08/14): a new scope whenever this game enters or
/// leaves a session, so solo crits before a join never use up the session's lines.
fn probe_scope_after(scope: u64, was_session: bool, in_session: bool) -> u64 {
    if was_session != in_session { scope + 1 } else { scope }
}

/// The probe's lines in the current scope (pure): [`CRIT_LINES`] a session, [`CRIT_SOLO_LINES`] for a stretch outside one.
fn probe_max(in_session: bool) -> u32 {
    if in_session { CRIT_LINES } else { CRIT_SOLO_LINES }
}

/// One probe line (pure). `gate`: whether the hit gate is hooked, this game is in a session, and the thrower.
fn probe_text(cid: u32, chr_type: i32, stage: Stage, (set, status, update): (SetAt, u8, u8), word: u64, gate: (bool, bool, Thrower)) -> String {
    format!(
        "crit_coop: crit on cid {cid} (chr type {chr_type}) ({}): set {}, status {status} update {update}, flag {:#x} (bit 3 {}) - {}",
        stage.words(),
        set_text(set),
        word,
        if word & FLAG_BIT != 0 { "up" } else { "down" },
        gate_text(stage, gate.0, gate.1, gate.2)
    )
}

#[derive(Default)]
pub struct CritCoop {
    /// Announce enable/disable once, not every frame.
    latch: Latch<bool>,
    /// Total flags cleared since install by build 23's open-field clear, for an occasional debug heartbeat.
    clears: u64,
    /// Enemies seen thrown or hit.
    seen: HashMap<usize, Seen>,
    /// Info lines written this session.
    lines: u32,
    /// Census lines written, the last load written and when this game's load last ended.
    load_lines: u32,
    load_written: u32,
    settled_since: Option<u64>,
    /// The ring's next event to read, and events lost (overwritten before the tick read them).
    read_upto: u64,
    lost: u64,
    /// The totals at the last totals line, when it was due, and the totals lines written.
    totals_at: [u64; 4],
    totals_ms: u64,
    totals_lines: u32,
    /// The tail table as the tick last wrote it (enemy, thrower handle).
    tail: [(usize, u64); TAIL_SLOTS],
    /// This frame: this player's handle and every player's in the player set (the probe's thrower class).
    main_handle: u64,
    player_handles: Vec<u64>,
    /// Last sweep of `seen`.
    swept_ms: u64,
    /// Spec 2026-12-08/14 decision 3: each character's throw node as last seen, the probe's lines (per session, and per
    /// stretch outside one: `probe_scope`, review), whether this game was in a session last frame, whether a player was
    /// throwing last frame and whether this frame wrote a "thrown" line.
    probes: HashMap<usize, Probe>,
    probe_lines: Lines,
    probe_scope: u64,
    in_session: bool,
    throwing_was: bool,
    thrown_this_frame: bool,
    /// Spec 2026-12-09/05: `crit_thrown_hits` and `crit_stance_kept` this frame; the players throwing (address, start,
    /// end) for the copy view; the per-crit lines written; frames each probe slot has been held for an enemy with no
    /// open window; windows that closed this frame (enemy, stance at the end).
    thrown_on: bool,
    stance_on: bool,
    throwers: Vec<(usize, u64, Option<u64>)>,
    crit_lines: u32,
    slot_stray: [u32; PROBE_SLOTS],
    closed: Vec<(usize, Option<f32>)>,
    /// Spec 2026-12-09b/08: opened hits followed for their line, and the lines written this session.
    hit_notes: Vec<HitNote>,
    hit_note_lines: u32,
}

impl CritCoop {
    pub fn new() -> Self {
        Self::default()
    }

    fn line(&mut self, text: String) {
        if self.lines < LINES_MAX {
            self.lines += 1;
            log::info!("{text}");
        } else if self.lines == LINES_MAX {
            self.lines += 1;
            log::info!("{}", cap_line("crit co-op lines", LINES_MAX, Per::Session));
        }
    }

    /// Build 23's clear (switch `crit_every_enemy` off): the open field's characters only, every frame
    /// the flag is up, crit or not.
    fn open_field_only(&mut self) {
        let _ = crate::sdk::with_instance_mut::<WorldChrMan, _>(|wcm| {
            for chr in wcm.open_field_chr_set.base.characters() {
                if !chr.chr_flags1c8.is_active() {
                    continue;
                }
                let flags = &mut chr.modules.action_flag.action_modifiers_flags;
                if flags.invincible_excluding_throw_attacks_defender() {
                    flags.set_invincible_excluding_throw_attacks_defender(false);
                    self.clears += 1;
                    if self.clears <= 5 || self.clears.is_multiple_of(500) {
                        log::debug!(
                            "crit co-op: cleared crit-invuln on cid={} (total {})",
                            chr.character_id,
                            self.clears,
                        );
                    }
                }
            }
        });
    }

    /// A probe line, inside [`CRIT_LINES`] a session ([`CRIT_SOLO_LINES`] a stretch outside one; one cap line after).
    fn probe_line(&mut self, text: String) {
        let max = probe_max(self.in_session);
        match self.probe_lines.admit(self.probe_scope, max) {
            Admit::Write => log::info!("{text}"),
            Admit::Cap if self.in_session => log::info!("{}", cap_line("crit co-op probe lines", max, Per::Session)),
            Admit::Cap => log::info!("log_budgets: crit co-op probe lines capped at {max} outside a session (a session gets its own {CRIT_LINES})"),
            Admit::Skip => {}
        }
    }

    /// One live map character (4/4): keep its throw time for the tail table and write the probe's stage lines. `at`: its
    /// set, load status and target, for the probe. Returns whether it is an enemy (for the load census).
    fn consider(&mut self, chr: NonNull<ChrIns>, now: u64, at: (SetAt, u8, u8)) -> bool {
        let addr = chr.as_ptr() as usize;
        // SAFETY: a live entry's `ChrIns` (the caller's 4/4 gate); a plain i32 field read without forming a reference to
        // the SDK's enum (an unknown value would be invalid as the enum).
        let chr_type = unsafe { (addr as *const u8).add(CHR_TYPE).cast::<i32>().read_unaligned() };
        if FRIENDLY.contains(&chr_type) {
            return false;
        }
        // SAFETY: as above; the game thread in WorldChrMan_PostPhysics, reads only.
        let chr = unsafe { chr.as_ref() };
        if !chr.chr_flags1c8.is_active() {
            return false;
        }
        let cid = chr.character_id;
        let flags = &chr.modules.action_flag.action_modifiers_flags;
        // SAFETY: the bitfield is one u64 (the SDK's `ChrActionModifiersFlags(u64)`), read as its word for the probe.
        let word = unsafe { std::ptr::from_ref(flags).cast::<u64>().read_unaligned() };
        let node = crate::claim_watch::throw_of(addr);
        let thrown_now = matches!(node, 4 | 6);
        if self.hit_notes.iter().any(|n| n.victim == addr) {
            let ta = &chr.modules.time_act;
            let anim = ta.anim_queue[(ta.read_idx as usize) % ta.anim_queue.len()].anim_id;
            for n in self.hit_notes.iter_mut().filter(|n| n.victim == addr) {
                if n.throw_after.is_none() {
                    n.throw_after = Some(node);
                    n.anim = Some(anim);
                } else if n.anim_after.is_none() {
                    n.anim_after = Some(anim);
                }
            }
        }
        // Spec 2026-12-09/05 decision 3: the window (thrown, then while bit 3 stays up after the get-up) and R-b2's stance.
        if thrown_now || self.seen.get(&addr).is_some_and(|s| s.window) {
            let stance = chr.modules.super_armor.sa_durability;
            let seen = self.seen.entry(addr).or_default();
            let was = seen.window;
            if thrown_now && !was {
                seen.throw_start_ms = Some(now);
                seen.getup_ms = None;
                seen.stance_at = [Some(stance), None];
            }
            seen.cid = cid;
            if !thrown_now && seen.getup_ms.is_none() {
                seen.getup_ms = Some(now);
                seen.stance_at[1] = Some(stance);
            }
            let capped = !thrown_now && seen.getup_ms.is_some_and(|g| now.saturating_sub(g) > unseamless_core::combat::CRIT_WINDOW_MAX_MS);
            seen.window = unseamless_core::combat::crit_window_open(node, word & FLAG_BIT != 0, was) && !capped;
            seen.last_ms = now;
            if was && !seen.window {
                self.closed.push((addr, Some(stance)));
            }
        }
        let mut thrower = 0;
        if thrown_now {
            let seen = self.seen.entry(addr).or_default();
            seen.thrown_ms = Some(now);
            seen.last_ms = now;
            let read = thrower_of(addr);
            if handle_known(read) {
                seen.thrower = read;
            }
            thrower = seen.thrower;
        }
        if !thrown_now && !self.probes.contains_key(&addr) {
            return true;
        }
        let p = self.probes.entry(addr).or_default();
        let stage = stage_of(p.was_thrown, thrown_now);
        p.was_thrown = thrown_now;
        p.last_ms = now;
        if let Some(stage) = stage {
            if stage == Stage::Thrown {
                self.thrown_this_frame = true;
                // A new crit: its first opened hit gets a line again.
                if let Some(seen) = self.seen.get_mut(&addr) {
                    seen.open_logged = false;
                }
            }
            let class = Thrower::of(thrower, self.main_handle, &self.player_handles);
            self.probe_line(probe_text(cid, chr_type, stage, at, word, (HOOKED.load(Ordering::Relaxed), self.in_session, class)));
        }
        true
    }

    /// The hook's notes since the last frame: one line per crit's first opened hit, one per enemy's refusal.
    fn drain(&mut self, now: u64) {
        let end = EVENT_NEXT.load(Ordering::Acquire);
        let start = self.read_upto.max(end.saturating_sub(EVENTS as u64));
        self.lost += start - self.read_upto;
        let opened = OPENED_LOCAL.load(Ordering::Relaxed) + OPENED_NETWORK.load(Ordering::Relaxed);
        for n in start..end {
            let Some(e) = read_event(n) else {
                self.lost += 1;
                continue;
            };
            if e.opened && self.hit_note_lines < HIT_NOTE_LINES_MAX && self.hit_notes.len() < EVENTS {
                self.hit_note_lines += 1;
                self.hit_notes.push(HitNote { victim: e.victim, cid: e.cid, hit: e.hit, throw: e.throw, ..HitNote::default() });
                if self.hit_note_lines == HIT_NOTE_LINES_MAX {
                    log::info!("{}", cap_line("crit co-op opened-hit lines", HIT_NOTE_LINES_MAX, Per::Session));
                }
            }
            let seen = self.seen.entry(e.victim).or_default();
            seen.last_ms = now;
            let text = if e.opened {
                if seen.open_logged {
                    continue;
                }
                seen.open_logged = true;
                let how = if matches!(e.throw, 4 | 6) {
                    How::Throw(e.throw)
                } else {
                    How::GetUp(seen.thrown_ms.map(|t| now.saturating_sub(t)))
                };
                opened_text(&e, how, opened)
            } else {
                if seen.refused_logged {
                    continue;
                }
                seen.refused_logged = true;
                refused_text(&e)
            };
            self.line(text);
        }
        self.read_upto = end;
    }

    /// The totals line every [`TOTALS_EVERY_MS`] when the window counted something.
    fn totals(&mut self, now: u64) {
        if now.saturating_sub(self.totals_ms) < TOTALS_EVERY_MS {
            return;
        }
        self.totals_ms = now;
        let total = [
            OPENED_LOCAL.load(Ordering::Relaxed),
            OPENED_NETWORK.load(Ordering::Relaxed),
            REFUSED.load(Ordering::Relaxed),
            MISMATCH.load(Ordering::Relaxed),
        ];
        let window: [u64; 4] = std::array::from_fn(|i| total[i].saturating_sub(self.totals_at[i]));
        self.totals_at = total;
        // Spec 2026-12-09/05: the thrower check (decision 2) and the zeroed stance (decision 4), since start.
        let more = format!(
            "; thrower check since start: {} handle match, {} copy view match, {} no match; {} opened hits' stance zeroed; {} release bytes kept 0 (crit_hit_no_release)",
            THROWER_COUNTS[0].load(Ordering::Relaxed),
            THROWER_COUNTS[1].load(Ordering::Relaxed),
            THROWER_COUNTS[2].load(Ordering::Relaxed),
            STANCE_ZEROED.load(Ordering::Relaxed),
            RELEASE_KEPT.load(Ordering::Relaxed)
        );
        if let Some(text) = totals_text(window, total, self.lost).map(|t| t + &more) {
            if self.totals_lines < TOTALS_LINES_MAX {
                self.totals_lines += 1;
                log::info!("{text}");
            } else if self.totals_lines == TOTALS_LINES_MAX {
                self.totals_lines += 1;
                log::info!("{}", cap_line("crit co-op totals lines", TOTALS_LINES_MAX, Per::Session));
            }
        }
    }

    /// The load census, once per load of this game.
    fn census(&mut self, now: u64, live: u32, other: u32) {
        let loads = crate::join_speed::loads();
        if crate::join_speed::loading() {
            self.settled_since = None;
            return;
        }
        let since = *self.settled_since.get_or_insert(now);
        if !load_due(self.load_written, loads, Some(since), now) {
            return;
        }
        self.load_written = loads;
        if self.load_lines < LOAD_LINES_MAX {
            self.load_lines += 1;
            log::info!("{}", load_text(loads, live, other));
        } else if self.load_lines == LOAD_LINES_MAX {
            self.load_lines += 1;
            log::info!("{}", cap_line("crit co-op load census lines", LOAD_LINES_MAX, Per::Session));
        }
    }
}

impl CritCoop {
    /// A per-crit line, inside [`CRIT_PROBE_LINES_MAX`] a session (one cap line after).
    fn crit_line(&mut self, text: String) {
        if self.crit_lines < CRIT_PROBE_LINES_MAX {
            self.crit_lines += 1;
            log::info!("{text}");
        } else if self.crit_lines == CRIT_PROBE_LINES_MAX {
            self.crit_lines += 1;
            log::info!("{}", cap_line("crit co-op per-crit lines", CRIT_PROBE_LINES_MAX, Per::Session));
        }
    }

    /// Spec 2026-12-09b/08: the opened-hit lines whose two frames were seen, or that waited four frames (the enemy no
    /// longer walked: `?` for what was not seen).
    fn flush_hit_notes(&mut self) {
        let mut keep = Vec::new();
        for mut n in std::mem::take(&mut self.hit_notes) {
            n.age = n.age.saturating_add(1);
            if n.anim_after.is_some() || n.age >= 4 {
                log::info!("{}", hit_note_text(&n));
            } else {
                keep.push(n);
            }
        }
        self.hit_notes = keep;
    }

    /// Spec 2026-12-09/05: the windows that closed this frame get their two lines and free their probe slots; a slot a
    /// hook holds for an enemy with no open window is freed after [`SLOT_STRAY_FRAMES`].
    fn close_crits(&mut self, now: u64) {
        // An enemy the walk no longer finds (dead, unloaded) closes its window after a second.
        for (addr, s) in &mut self.seen {
            if s.window && now.saturating_sub(s.last_ms) > 1_000 {
                s.window = false;
                self.closed.push((*addr, None));
            }
        }
        for (addr, end) in std::mem::take(&mut self.closed) {
            let Some(seen) = self.seen.get(&addr) else { continue };
            let (cid, start, getup, stance) = (seen.cid, seen.throw_start_ms, seen.getup_ms, seen.stance_at);
            let counts = probe_slot(addr, false).map(take_counts).unwrap_or_default();
            let thrown_ms = start.map(|s| getup.unwrap_or(now).saturating_sub(s));
            self.crit_line(crit_hits_text(cid, thrown_ms, &counts));
            self.crit_line(crit_stance_text(cid, [stance[0], stance[1], end], &counts, self.stance_on));
        }
        for (i, stray) in self.slot_stray.iter_mut().enumerate() {
            let victim = PROBE_VICTIM[i].load(Ordering::Acquire);
            if victim == 0 || self.seen.get(&victim).is_some_and(|s| s.window) {
                *stray = 0;
                continue;
            }
            *stray += 1;
            if *stray >= SLOT_STRAY_FRAMES {
                *stray = 0;
                let _ = take_counts(i);
            }
        }
    }

    /// Decision 2's copy view: the players of this game throwing now, kept after their throw ends while an enemy whose
    /// throw began within a second of theirs still has its window open; written to [`THROWERS`].
    fn update_throwers(&mut self, throwing: &[usize], now: u64) {
        for &p in throwing {
            match self.throwers.iter_mut().find(|t| t.0 == p) {
                Some(t) if t.2.is_some() => *t = (p, now, None),
                Some(_) => {}
                None => self.throwers.push((p, now, None)),
            }
        }
        for t in &mut self.throwers {
            if t.2.is_none() && !throwing.contains(&t.0) {
                t.2 = Some(now);
            }
        }
        let windows: Vec<u64> = self.seen.values().filter(|s| s.window).filter_map(|s| s.throw_start_ms).collect();
        self.throwers.retain(|&(_, start, end)| {
            end.is_none() || windows.iter().any(|&w| w + 1_000 >= start && w <= end.unwrap_or(now) + 1_000)
        });
        self.throwers.truncate(THROWER_SLOTS);
        for (i, slot) in THROWERS.iter().enumerate() {
            slot.store(self.throwers.get(i).map_or(0, |t| t.0), Ordering::Relaxed);
        }
    }
}

impl Feature for CritCoop {
    fn name(&self) -> &'static str {
        "crit-coop"
    }

    fn phase(&self) -> CSTaskGroupIndex {
        // After the behavior update (which sets the throw nodes) - see module docs.
        CSTaskGroupIndex::WorldChrMan_PostPhysics
    }

    fn on_frame(&mut self, _tick: Tick) {
        // Host-enforced toggle (synced via SharedSettings). Off ⇒ the hook opens nothing and nothing is cleared, so the
        // flag keeps its vanilla behavior. Announce only on enable/disable.
        let enabled = crate::state::with(|c| c.gameplay.crit_coop);
        let every = crate::solo_rules::live_crit_every_enemy();
        // Review of item 157: solo play keeps every vanilla answer (the hook opens hits only in a session).
        let in_session = crate::sdk::with_instance::<CSSessionManager, _>(|s| {
            matches!(crate::session::read(s).lobby_state, LobbyState::Host | LobbyState::Client)
        })
        .unwrap_or(false);
        GATE_ON.store(enabled && every && in_session, Ordering::Relaxed);
        // Spec 2026-12-09/05: the two switches the hooks read.
        self.thrown_on = crate::solo_rules::live_crit_thrown_hits();
        self.stance_on = crate::solo_rules::live_crit_stance_kept();
        THROWN_ON.store(self.thrown_on, Ordering::Relaxed);
        STANCE_ON.store(self.stance_on, Ordering::Relaxed);
        NO_RELEASE_ON.store(crate::solo_rules::live_crit_hit_no_release(), Ordering::Relaxed);
        if self.latch.changed(&enabled) {
            log::info!(
                "crit co-op {} ({})",
                if enabled { "enabled" } else { "disabled" },
                if every { "every enemy set, during crits only" } else { "open field only (build 23)" }
            );
        }
        if !enabled {
            return;
        }
        if !every {
            self.open_field_only();
            return;
        }

        let now = crate::net_watch::mono_ms();
        // Review of spec 2026-12-08/14: the probe's budget starts over on entering or leaving a session.
        self.probe_scope = probe_scope_after(self.probe_scope, self.in_session, in_session);
        if in_session != self.in_session {
            self.throwing_was = false;
        }
        self.in_session = in_session;
        // `None` = no WorldChrMan singleton yet (menu / loading); nothing to walk, retry next frame.
        let counts = crate::sdk::with_instance::<WorldChrMan, _>(|wcm| {
            let main = wcm.main_player.as_ref().map(|p| p.as_ptr() as usize).unwrap_or(0);
            MAIN.store(main, Ordering::Relaxed);
            self.main_handle = if main != 0 { peek::<u64>(main + CHR_HANDLE) } else { 0 };
            // Every live player's handle in this game (the probe's thrower class).
            self.player_handles.clear();
            for (_, status, target, chr) in walk_entries(&wcm.player_chr_set) {
                if walked(status, target) {
                    self.player_handles.push(peek::<u64>(chr.as_ptr() as usize + CHR_HANDLE));
                }
            }
            // The sets that hold players, ghosts, spirit summons and debug characters: never walked.
            let skip = [
                wcm.player_chr_set.entries.as_ptr() as usize,
                wcm.ghost_chr_set.entries.as_ptr() as usize,
                wcm.summon_buddy_chr_set.entries.as_ptr() as usize,
                wcm.debug_chr_set.entries.as_ptr() as usize,
            ];
            // The probe's "none seen" line only (log only): a player in this game starting a throw.
            let throwing: Vec<usize> = walk_entries(&wcm.player_chr_set)
                .filter(|(_, status, target, chr)| walked(*status, *target) && matches!(crate::claim_watch::throw_of(chr.as_ptr() as usize), 3 | 5))
                .map(|(_, _, _, chr)| chr.as_ptr() as usize)
                .collect();
            let player_throwing = !throwing.is_empty();
            let open_field: &ChrSet<ChrIns> = &wcm.open_field_chr_set.base;
            let open_ptr = open_field.entries.as_ptr() as usize;
            let mut sets: Vec<(SetAt, &ChrSet<ChrIns>)> = vec![(SetAt::OpenField, open_field)];
            for (i, slot) in wcm.chr_sets.iter().enumerate() {
                if let Some(set) = slot {
                    let set: &ChrSet<ChrIns> = set;
                    let ptr = set.entries.as_ptr() as usize;
                    if ptr != open_ptr && !skip.contains(&ptr) {
                        sets.push((SetAt::ChrSets(i), set));
                    }
                }
            }
            self.thrown_this_frame = false;
            let (mut live, mut other) = (0u32, 0u32);
            for (at, set) in sets {
                for (_, status, target, chr) in walk_entries(set) {
                    if !walked(status, target) {
                        other += 1;
                        continue;
                    }
                    if self.consider(chr, now, (at, status, target)) {
                        live += 1;
                    }
                }
            }
            // Decision 3: a player in this game started a throw and no enemy here was seen thrown in that frame.
            if player_throwing && !self.throwing_was && !self.thrown_this_frame {
                self.probe_line(
                    "crit_coop: crit on none seen (a player throwing): set -, status -, flag - - no enemy's throw node says thrown in this frame".to_string(),
                );
            }
            self.throwing_was = player_throwing;
            (live, other, throwing)
        });
        let counts = counts.map(|(live, other, throwing)| {
            self.update_throwers(&throwing, now);
            (live, other)
        });

        // The tail table the hook reads: enemies thrown within TAIL_MS (build 25), or (spec 2026-12-09/05 decision 3,
        // `crit_thrown_hits`) the enemies whose crit window is open.
        let wanted = if self.thrown_on {
            let open: Vec<(usize, u64, u64)> =
                self.seen.iter().filter(|(_, s)| s.window).map(|(a, s)| (*a, s.throw_start_ms.unwrap_or(0), s.thrower)).collect();
            window_list(&open)
        } else {
            let thrown: Vec<(usize, u64, u64)> = self.seen.iter().filter_map(|(a, s)| s.thrown_ms.map(|t| (*a, t, s.thrower))).collect();
            tail_list(&thrown, now)
        };
        let slots = tail_slots(&self.tail, &wanted);
        for (i, (new, old)) in slots.iter().zip(self.tail).enumerate() {
            if *new != old {
                put_tail(i, new.0, new.1);
            }
        }
        self.tail = slots;
        self.close_crits(now);
        self.flush_hit_notes();
        self.drain(now);
        self.totals(now);
        if let Some((live, other)) = counts {
            self.census(now, live, other);
        }

        if now.saturating_sub(self.swept_ms) >= 10_000 {
            self.swept_ms = now;
            self.seen.retain(|_, s| now.saturating_sub(s.last_ms) < FORGET_MS);
            self.probes.retain(|_, p| now.saturating_sub(p.last_ms) < FORGET_MS);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eldenring::cs::{CSChrActionFlagModule, ChrInsModuleContainer};

    const ENEMY: i32 = 5;

    /// Spec 2026-12-09/05 (PORT item 162): the may-hit hook's site, resume and frame, and the probe's fields.
    #[test]
    fn the_thrown_hooks_sit_where_charted() {
        assert_eq!(CRIT_INVINCIBLE_OFFSET + CRIT_INVINCIBLE_PROLOGUE.len(), CRIT_INVINCIBLE_RESUME_OFFSET);
        assert_eq!(CRIT_INVINCIBLE_OFFSET - CRIT_MAYHIT_OFFSET, 0xb0, "inside the may-hit");
        assert_eq!(&CRIT_INVINCIBLE_PROLOGUE[11..], &[0xFF, 0x90, 0xD8, 0x01, 0x00, 0x00], "the call of slot +0x1D8");
        assert_eq!(MAYHIT_RETURN_AT, 3 * 8 + 0x60);
        assert_eq!(CRIT_MAYHIT_NORMAL_RETURN_OFFSET - CRIT_HIT_TEST_OFFSET, 0x450, "inside the hit test (0x65B bytes)");
        assert_eq!(CHR_DEBUG_FLAGS, 0x538);
        assert_eq!(CHR_FLAGS_1C5, 0x1c5);
        assert_eq!(CRIT_HIT_TEST_PROLOGUE.len(), 17);
        assert_eq!(hundredths(12.345), 1234);
        assert_eq!(hundredths(-3.0), 0);
        assert_eq!(hundredths(f32::NAN), 0);
    }

    /// Decision 2: the handle first; the copy view only with `crit_thrown_hits` (build 25 otherwise).
    #[test]
    fn the_copy_view_tells_the_thrower() {
        assert_eq!(thrower_is(true, false, false), ThrowerIs::Handle);
        assert_eq!(thrower_is(true, true, true), ThrowerIs::Handle);
        assert_eq!(thrower_is(false, true, true), ThrowerIs::View);
        assert_eq!(thrower_is(false, false, true), ThrowerIs::Other, "switch off: build 25");
        assert_eq!(thrower_is(false, true, false), ThrowerIs::Other);
    }

    /// Decision 3: the tail table holds the enemies whose window is open, the most recent throw first.
    #[test]
    fn the_window_list_holds_the_open_crits() {
        let list = window_list(&[(0xa, 100, 1), (0xb, 300, 2), (0xc, 200, 3)]);
        assert_eq!(list, vec![(0xb, 2), (0xc, 3), (0xa, 1)]);
        let many: Vec<(usize, u64, u64)> = (1..=10).map(|i| (i, i as u64, 0)).collect();
        assert_eq!(window_list(&many).len(), TAIL_SLOTS);
        assert_eq!(window_list(&many)[0].0, 10);
    }

    /// The per-crit lines (decision 1's probe, R-b2).
    #[test]
    fn the_per_crit_lines_name_the_exits_and_the_stance() {
        let mut c = CritCounts { calls: 5, passed: 3, slot7: 3, opened: 4, carried: 40.0, took: 0.0, ..CritCounts::default() };
        c.exits[HitExit::Invincible(0).index()] = 3;
        c.exits[HitExit::None.index()] = 2;
        let t = crit_hits_text(2130, Some(3565), &c);
        assert!(t.starts_with("crit co-op: enemy cid 2130 get-up after 3565 ms: hit-test calls by non-thrower 5, exits by bit 0 (perfect invincibility) 3, none 2"));
        assert!(t.ends_with("invincibility test answered 3, slot-7 hits 3"));
        let none = crit_hits_text(2130, None, &CritCounts::default());
        assert!(none.contains("get-up after ? ms") && none.contains("nobody else swung") && none.contains("exits by -"));
        let s = crit_stance_text(2130, [Some(80.0), Some(80.0), None], &c, true);
        assert_eq!(s, "crit co-op: enemy cid 2130 stance 80.0 -> 80.0 -> ?; 4 opened hits took 0.0 (carried 40.0, zeroed: crit_stance_kept)");
        assert!(crit_stance_text(1, [None; 3], &c, false).ends_with("kept: crit_stance_kept off)"));
    }

    /// PORT item 157: a player's hit on an enemy in its crit (thrown, or in the get-up tail) is opened; with no throw
    /// seen it is refused (and counted); everything else is the game's own answer.
    #[test]
    fn only_a_players_hit_on_an_enemy_in_its_crit_is_opened() {
        let up = FLAG_BIT;
        assert_eq!(gate_verdict(up, false, true, false, ENEMY, 4, false, false), Gate::Open, "thrown (4)");
        assert_eq!(gate_verdict(up, false, true, false, ENEMY, 6, false, false), Gate::Open, "thrown (6)");
        assert_eq!(gate_verdict(up, false, true, false, ENEMY, 0, true, false), Gate::Open, "the get-up");
        assert_eq!(gate_verdict(up, false, true, false, -1, 0, true, false), Gate::Open, "no chr type is an enemy");
        assert_eq!(gate_verdict(up, false, true, false, ENEMY, 0, false, false), Gate::Refuse, "no throw seen");
        assert_eq!(gate_verdict(up, false, true, false, ENEMY, 3, false, false), Gate::Refuse, "3 is the thrower's state");
        // The flag down, bit 2 up, or the throw's own hit: the game's answer.
        assert_eq!(gate_verdict(0, false, true, false, ENEMY, 4, true, false), Gate::Pass);
        assert_eq!(gate_verdict(up | THROW_ATTACKER_BIT, false, true, false, ENEMY, 4, true, false), Gate::Pass);
        assert_eq!(gate_verdict(up, true, true, false, ENEMY, 4, true, false), Gate::Pass);
        // Not a player's hit, or a player / friendly victim: never opened.
        assert_eq!(gate_verdict(up, false, false, false, ENEMY, 4, true, false), Gate::Pass);
        assert_eq!(gate_verdict(up, false, true, true, ENEMY, 4, true, false), Gate::Pass);
        for friendly in FRIENDLY {
            assert_eq!(gate_verdict(up, false, true, false, friendly, 4, true, false), Gate::Pass, "chr type {friendly}");
        }
        // Review of item 157: the thrower's own hits (a projectile or lingering hit of the player doing the crit, a
        // follow-up in the get-up) keep the vanilla refusal, thrown or in the tail.
        assert_eq!(gate_verdict(up, false, true, false, ENEMY, 4, false, true), Gate::Pass, "the thrower, thrown");
        assert_eq!(gate_verdict(up, false, true, false, ENEMY, 0, true, true), Gate::Pass, "the thrower, get-up");
    }

    /// Review of item 157: the thrower is told by handle; an empty or unread handle names nobody.
    #[test]
    fn the_thrower_is_told_by_its_handle() {
        let main = 0x0010_0000_0000_0005u64;
        let copy = 0x0010_0000_0000_0009u64;
        assert!(handle_known(main));
        assert!(!handle_known(0));
        assert!(!handle_known(0x1234_5678_ffff_ffff), "selector u32::MAX is the SDK's empty handle");
        assert_eq!(Thrower::of(main, main, &[main, copy]), Thrower::Own);
        assert_eq!(Thrower::of(copy, main, &[main, copy]), Thrower::Copy);
        assert_eq!(Thrower::of(0x0020_0000_0000_0001, main, &[main, copy]), Thrower::NotPlayer);
        assert_eq!(Thrower::of(u64::from(u32::MAX), main, &[main]), Thrower::Unread);
        assert_eq!(Thrower::of(0, 0, &[]), Thrower::Unread, "no main read: still nobody");
        assert_eq!(NODE_COUNTER_PARTY, 0x18, "CSPairAnimNode+0x18 at the start of CSThrowNode");
        assert_eq!(THROW_MODULE_NODE, 0x10, "claim_watch's THROW_NODE");
    }

    /// Review of item 157: only the 0x0F receive's call is the network path; the slot-7 calls (r9b = 1 on some) are
    /// local. The apply's frame puts its return address 0x48 above rsp at the gate.
    #[test]
    fn only_the_receives_call_is_the_network_path() {
        assert!(network_call(0x50_f83a));
        for local in [0x44_5848, 0x44_5975, 0x44_d2c5, 0x52_291f, 0] {
            assert!(!network_call(local), "{local:#x}");
        }
        // mov [rsp+18h],rbx (no rsp change), push rbp, push rsi, push rdi, sub rsp,30h.
        assert_eq!(CRIT_APPLY_PROLOGUE[11] as usize + 3 * 8, APPLY_RETURN_AT);
        assert_eq!(&CRIT_APPLY_PROLOGUE[5..8], &[0x55, 0x56, 0x57]);
    }

    /// Players, phantoms and NPC summons are never opened; enemies (chr type 5 or none) are.
    #[test]
    fn friendly_characters_are_never_touched() {
        for friendly in [0, 1, 2, 8, 17, 19] {
            assert!(FRIENDLY.contains(&friendly));
        }
        for enemy in [-1, 5, 20, 21] {
            assert!(!FRIENDLY.contains(&enemy));
        }
    }

    /// The hook redoes exactly the three loads it replaces: the prologue's displacements are the SDK's fields, the
    /// resume point is right after them, and the walk's live entry is 4/4.
    #[test]
    fn the_gate_redoes_the_loads_it_replaces() {
        assert_eq!(CRIT_GATE_RESUME_OFFSET, CRIT_GATE_OFFSET + CRIT_GATE_PROLOGUE.len());
        assert!(CRIT_GATE_PROLOGUE.len() >= crate::hook::HOOK_JUMP_LEN);
        assert_eq!(u32::from_le_bytes(CRIT_GATE_PROLOGUE[3..7].try_into().unwrap()) as usize, CHR_MODULES);
        assert_eq!(CRIT_GATE_PROLOGUE[10] as usize, MODULE_ACTION_FLAG);
        assert_eq!(CRIT_GATE_PROLOGUE[14] as usize, ACTION_WORD);
        assert_eq!(std::mem::offset_of!(ChrIns, modules), CHR_MODULES);
        assert_eq!(std::mem::offset_of!(ChrInsModuleContainer, action_flag), MODULE_ACTION_FLAG);
        assert_eq!(std::mem::offset_of!(CSChrActionFlagModule, action_modifiers_flags), ACTION_WORD);
        assert_eq!(CRIT_PLAYER_INS_VTABLE_OFFSET, 0x2a8_1cb0);
        assert!(walked(4, 4));
        assert!(!walked(2, 2), "inactive");
        assert!(!walked(4, 2) && !walked(2, 4));
    }

    /// The ring's words carry every field, a negative chr type included.
    #[test]
    fn an_event_survives_its_words() {
        let hit = HitBytes { b24: -3, k70: -1, d9: 0xff, kept: true };
        let e = Event { victim: 0x7ff6_1234_5670, cid: 10_000_700, chr_type: -1, throw: 6, network: true, own: false, opened: true, hit };
        let (ids, bits) = pack_event(&e);
        assert_eq!(unpack_event(e.victim, ids, bits), e);
        let hit = HitBytes { b24: 127, k70: i32::MAX, d9: 2, kept: false };
        let f = Event { victim: 1, cid: u32::MAX, chr_type: 5, throw: 0, network: false, own: true, opened: false, hit };
        let (ids, bits) = pack_event(&f);
        assert_eq!(unpack_event(1, ids, bits), f);
        let g = Event { victim: 2, hit: HitBytes { k70: i32::MIN, ..HitBytes::default() }, ..Event::default() };
        let (ids, bits) = pack_event(&g);
        assert_eq!(unpack_event(2, ids, bits), g);
    }

    /// Spec 2026-12-09b/08 decision 3: a crit nobody else swung at says so; one with swings does not.
    #[test]
    fn the_per_crit_line_says_nobody_swung() {
        let none = crit_hits_text(2130, Some(5667), &CritCounts::default());
        assert!(none.starts_with("crit co-op: enemy cid 2130 get-up after 5667 ms: hit-test calls by non-thrower 0 (nobody else swung),"));
        let two = crit_hits_text(2130, Some(5017), &CritCounts { calls: 2, ..CritCounts::default() });
        assert!(!two.contains("nobody else swung") && !two.contains("filter"));
    }

    /// Spec 2026-12-09b/08: the opened-hit line names the bytes, the throw state a frame later, the two animations and
    /// what happened to the release byte.
    #[test]
    fn the_opened_hit_line_names_the_release_byte() {
        let mut n = HitNote {
            victim: 1,
            cid: 2130,
            hit: HitBytes { b24: 1, k70: -1, d9: 0, kept: true },
            throw: 4,
            throw_after: Some(4),
            anim: Some(2011010),
            anim_after: Some(2011010),
            age: 2,
        };
        assert_eq!(
            hit_note_text(&n),
            "crit co-op: opened hit on cid 2130: struct +0x24 1 +0x70 -1 +0xD9 0; throw state 4 -> 4 one frame later, animation 2011010 -> 2011010; release byte kept 0"
        );
        n.hit.kept = false;
        n.throw_after = Some(0);
        n.anim_after = None;
        assert!(hit_note_text(&n).ends_with("throw state 4 -> 0 one frame later, animation 2011010 -> ?; release byte left"));
        n.hit = HitBytes { b24: 0, kept: true, ..n.hit };
        assert!(hit_note_text(&n).ends_with("release byte kept 0 (it read 0: nothing written)"));
    }

    /// The hook's ring hands each event to the tick once; an event overwritten before the tick reads it is gone.
    #[test]
    fn the_ring_hands_events_to_the_tick() {
        let first = EVENT_NEXT.load(Ordering::Relaxed);
        let e = Event { victim: 0x1234_0000, cid: 7, chr_type: 5, throw: 4, network: false, own: true, opened: true, ..Event::default() };
        record(&e);
        assert_eq!(read_event(first), Some(e));
        assert_eq!(read_event(first + 1), None, "not written yet");
        for _ in 0..EVENTS {
            record(&Event { cid: 8, ..e });
        }
        assert_eq!(read_event(first), None, "overwritten");
        assert_eq!(read_event(first + EVENTS as u64).map(|x| x.cid), Some(8));
    }

    /// The tail table holds the enemies thrown within 3 s, most recent first, at most eight.
    #[test]
    fn the_tail_table_holds_the_recent_throws() {
        let now = 100_000;
        let list = tail_list(&[(0xa, now - 100, 1), (0xb, now - TAIL_MS - 1, 2), (0xc, now, 3), (0xd, now - TAIL_MS, 0)], now);
        assert_eq!(list, [(0xc, 3), (0xa, 1), (0xd, 0)]);
        let many: Vec<(usize, u64, u64)> = (1..=12).map(|i| (i, now - i as u64, 7)).collect();
        assert_eq!(tail_list(&many, now).iter().map(|(a, _)| *a).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6, 7, 8]);
    }

    /// Review of item 157: a kept enemy keeps its slot (the hook never sees it move), a new one takes a freed slot, a
    /// changed thrower is a new entry.
    #[test]
    fn a_kept_enemy_keeps_its_tail_slot() {
        let mut cur = [(0usize, 0u64); TAIL_SLOTS];
        cur[0] = (0xa, 1);
        cur[1] = (0xb, 2);
        cur[2] = (0xc, 3);
        let next = tail_slots(&cur, &[(0xd, 4), (0xc, 3), (0xa, 1)]);
        assert_eq!(next[0], (0xa, 1));
        assert_eq!(next[1], (0xd, 4), "the freed slot");
        assert_eq!(next[2], (0xc, 3));
        assert!(next[3..].iter().all(|s| *s == (0, 0)));
        let rethrown = tail_slots(&next, &[(0xa, 9)]);
        assert_eq!(rethrown[0], (0xa, 9), "a new thrower is written again");
        assert!(rethrown[1..].iter().all(|s| *s == (0, 0)));
        let full: Vec<(usize, u64)> = (1..=TAIL_SLOTS).map(|i| (i, 0)).collect();
        assert_eq!(tail_slots(&[(0, 0); TAIL_SLOTS], &full).map(|(a, _)| a), [1, 2, 3, 4, 5, 6, 7, 8]);
    }

    /// The lines of an opened hit, a refusal, a load and the totals.
    #[test]
    fn the_lines_name_the_hit() {
        let e = Event { victim: 1, cid: 21_000_850, chr_type: 5, throw: 4, network: true, own: false, opened: true, ..Event::default() };
        assert_eq!(
            opened_text(&e, How::Throw(4), 3),
            "crit co-op: enemy cid 21000850 (chr type 5) took a hit from player copy during its crit (network apply; throw state 4; 3 hits opened)"
        );
        let own = Event { network: false, own: true, throw: 0, ..e };
        assert_eq!(
            opened_text(&own, How::GetUp(Some(1200)), 1),
            "crit co-op: enemy cid 21000850 (chr type 5) took a hit from own player during its crit (local apply; get-up 1200 ms after; 1 hits opened)"
        );
        assert!(opened_text(&own, How::GetUp(None), 1).contains("get-up, time not seen"));
        assert_eq!(
            refused_text(&Event { opened: false, ..own }),
            "crit co-op: enemy cid 21000850 (chr type 5) kept its vanilla invincibility: a hit from own player was refused with no throw seen (local apply; throw state 0)"
        );
        assert_eq!(
            load_text(3, 15, 45),
            "crit co-op: load 3: 15 enemies live at status 4 / target 4 in the walked sets (45 entries at any other status)"
        );
        assert_eq!(totals_text([0; 4], [5, 1, 0, 0], 0), None);
        assert!(totals_text([1, 0, 0, 0], [5, 1, 0, 0], 2).unwrap().starts_with("crit co-op: in the last 60 s 1 hits opened local, 0 network"));
    }

    /// Once per load: after the load ends and settles; never twice for one load.
    #[test]
    fn the_census_is_written_once_per_load() {
        assert!(!load_due(0, 1, None, 10_000), "still loading");
        assert!(!load_due(0, 1, Some(9_000), 10_000), "not settled");
        assert!(load_due(0, 1, Some(5_000), 10_000));
        assert!(!load_due(1, 1, Some(0), 10_000), "written");
    }

    /// Spec 2026-12-08/14 decision 3: the probe's stages and its line.
    #[test]
    fn the_probe_names_each_crit_stage() {
        assert_eq!(stage_of(false, true), Some(Stage::Thrown));
        assert_eq!(stage_of(true, false), Some(Stage::GetUp));
        assert_eq!(stage_of(true, true), None);
        assert_eq!(stage_of(false, false), None);
        assert_eq!(
            probe_text(10000700, 5, Stage::Thrown, (SetAt::ChrSets(3), 4, 4), 0x8, (true, true, Thrower::Copy)),
            "crit_coop: crit on cid 10000700 (chr type 5) (thrown): set chr_sets[3], status 4 update 4, flag 0x8 (bit 3 up) - the hit gate opens the other players' hits (thrower a player copy)"
        );
        assert_eq!(
            probe_text(1, 5, Stage::GetUp, (SetAt::OpenField, 4, 4), 0x10, (true, true, Thrower::Unread)),
            "crit_coop: crit on cid 1 (chr type 5) (the get-up): set open field, status 4 update 4, flag 0x10 (bit 3 down) - the hit gate keeps the other players' hits open 3000 ms"
        );
        assert!(probe_text(1, 5, Stage::Thrown, (SetAt::OpenField, 4, 4), 0x8, (true, true, Thrower::Own)).ends_with("(thrower own player)"));
        assert!(probe_text(1, 5, Stage::Thrown, (SetAt::OpenField, 4, 4), 0x8, (true, true, Thrower::Unread)).ends_with("(thrower not read (every player's hit opens))"));
        assert!(probe_text(1, 5, Stage::Thrown, (SetAt::OpenField, 4, 4), 0x8, (true, false, Thrower::Own)).ends_with("no session: hits stay vanilla"));
        assert!(probe_text(1, 5, Stage::Thrown, (SetAt::OpenField, 4, 4), 0, (false, true, Thrower::Own)).ends_with("not hooked: hits stay vanilla"));
    }

    /// Review of spec 2026-12-08/14: solo crits before a join use their own small budget; the session's first throws
    /// still get its 50 lines; leaving and joining again starts over.
    #[test]
    fn solo_crits_never_use_up_the_sessions_probe_lines() {
        let mut lines = Lines::default();
        let mut scope = probe_scope_after(0, false, false);
        for _ in 0..CRIT_SOLO_LINES {
            assert_eq!(lines.admit(scope, probe_max(false)), Admit::Write);
        }
        assert_eq!(lines.admit(scope, probe_max(false)), Admit::Cap, "20 solo crits");
        assert_eq!(lines.admit(scope, probe_max(false)), Admit::Skip);
        scope = probe_scope_after(scope, false, true);
        for _ in 0..CRIT_LINES {
            assert_eq!(lines.admit(scope, probe_max(true)), Admit::Write, "the session's own lines");
        }
        assert_eq!(lines.admit(scope, probe_max(true)), Admit::Cap);
        assert_eq!(probe_scope_after(scope, true, true), scope, "the same session");
        let left = probe_scope_after(scope, true, false);
        let again = probe_scope_after(left, false, true);
        assert!(left != scope && again != left);
        assert_eq!(lines.admit(again, probe_max(true)), Admit::Write, "a rejoin is a new session");
        assert_eq!(set_text(SetAt::ChrSets(41)), "chr_sets[41]");
    }
}
