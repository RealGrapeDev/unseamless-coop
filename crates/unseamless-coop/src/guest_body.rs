//! The guest's body, spirits and runes follow the rules of the world's owner
//! (docs/plans/2026-12-28/14-the-guests-body-follows-the-hosts-rules.md, PORT item 200; the pure rules are
//! `unseamless_core::guest_body`). Owner: "Nothing should be blocked because it's multiplayer", "the guest can do by hand
//! everything the host can". Static analysis of 2.7.2.0 (read-only); five places of the exe still treated a guest as a visitor:
//! - its TEAM (live switch `guest_team_as_host`): a joined guest is type 1, and `0x140D4BEA0` (a player's type and role -> the first
//!   byte of its RoleParam row) says team 2. In the relation table `0x143B2B3F0` teams 1 and 2 differ towards 25-28 and 46 only: a
//!   hostile NPC is an enemy of team 1 and nobody to team 2, for hits (`0x1404449D0`), lock-on (`0x14051B8B0`) and the
//!   enemies' own search. The hook answers team 1 for such a body, on every game that has one (the guest's own and its
//!   copies). Its two callers are the type setter's team step (`0x1403F7840`) and a player character's creation
//!   (`0x14050C950`), so each body gets it when it is made or changes its type; nothing is kept or put back, and
//!   nobody has type 1 alone. No code compares a player's team byte with 1 or 2 (all 57 callers of its getter `0x1403F1C90` read);
//! - RANDOM WAITS (`guest_random_waits`): 1001[2] and its two frame forms start switched off on a joined game when the event is
//!   shared (`0x1409FA6D0` and bit 1 of the event's +0x3C), and end only with the host's copy. They count here too; the first
//!   game to end carries the other with the game's own 0x31, which a copy that is past the step drops (`0x140584FBA`);
//! - the SACRIFICIAL TWIG and its tear (`guest_rune_drop`): the death step `0x14065B710` reads them for types 0 and 8 only; its
//!   answer (GameDataMan +0xD4 / +0xD8) is what the rune drop asks (`0x1405A4285` -> `0x1405A9351`);
//! - LOST RUNES in a closed arena (`guest_rune_drop`): 2003[35] moves them in the player's own world only (`0x1405FCF70`).
//!
//! (The fifth, the spirit's "host player" target, is with the other spirit patches in solo_feel.rs.)

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};

use ilhook::x64::{CallbackOption, HookFlags, Registers};
use unseamless_core::guest_body as rule;

use crate::solo_rules::{Live, live_patch};

/// `team(rcx: &{.., +4 type, +8 RoleParam row}, edx role) -> al`.
const ROLE_TEAM_OFFSET: usize = 0x1_40d4_bea0 - 0x1_4000_0000;
const ROLE_TEAM_PROLOGUE: [u8; 19] =
    [0x48, 0x89, 0x5C, 0x24, 0x08, 0x57, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x41, 0x08, 0x8B, 0xFA, 0x48, 0x85, 0xC0];
const ROLE_TYPE: usize = 4;
/// GameDataMan, and its "the runes were kept" words the death step writes (`0x1402587A0` / `0x140258780`).
const GAME_DATA_MAN_OFFSET: usize = 0x1_43d6_4fb8 - 0x1_4000_0000;
const RUNES_KEPT_KIND: usize = 0xd4;
const RUNES_KEPT: usize = 0xd8;

static BASE: AtomicUsize = AtomicUsize::new(0);
static ARMED: AtomicBool = AtomicBool::new(false);
static TEAM_LINES: AtomicU32 = AtomicU32::new(0);
const TEAM_LINES_MAX: u32 = 40;
/// The "runes kept" word of the last frame.
static KEPT_BEFORE: AtomicU8 = AtomicU8::new(0);

fn peek<T: Copy + Default>(addr: usize) -> T {
    crate::patch::field::<T>(addr, 0)
}

/// The boot patches and the team hook (solo_rules' install).
pub fn install(base: usize) {
    BASE.store(base, Ordering::Relaxed);
    const XOR_EAX: &[u8] = &[0x31, 0xC0, 0x0F, 0x1F, 0x00];
    const YES: &[u8] = &[0xB0, 0x01, 0x0F, 0x1F, 0x00];
    // `cmp [type], 0; je` -> `jmp`: the own player's type is not asked (the function asked "is this the own player" first).
    live_patch(
        Live::GuestRuneDrop,
        "the Sacrificial Twig and its tear are read for a guest (0x14065B74A)",
        pelite::pattern!("39 28 74 1D 83 CB 02 48 8D 54 24 60 48 8B CF"),
        2,
        0x74,
        &[0xEB],
    );
    live_patch(
        Live::GuestRuneDrop,
        "a script moves a guest's lost runes out of the arena (0x1405FCFA7)",
        pelite::pattern!("D6 03 00 00 E8 E4 E2 07 00 84 C0 0F 84"),
        4,
        0xE8,
        YES,
    );
    live_patch(
        Live::GuestRandomWaits,
        "a random wait counts on a guest (seconds, 0x140576E8D)",
        pelite::pattern!("00 48 8B C8 E8 3E 38 48 00 84 C0 74 0F"),
        4,
        0xE8,
        XOR_EAX,
    );
    live_patch(
        Live::GuestRandomWaits,
        "a random wait counts on a guest (frames, 0x140576F04)",
        pelite::pattern!("00 48 8B C8 E8 C7 37 48 00 84 C0 74 0F"),
        4,
        0xE8,
        XOR_EAX,
    );
    live_patch(
        Live::GuestRandomWaits,
        "a random wait counts on a guest (real frames, 0x140576F6F)",
        pelite::pattern!("00 48 8B C8 E8 5C 37 48 00 84 C0 74 0F"),
        4,
        0xE8,
        XOR_EAX,
    );
    let site = base + ROLE_TEAM_OFFSET;
    if !crate::door_watch::code_matches(site, &ROLE_TEAM_PROLOGUE) {
        log::warn!("guest_body: a player's team is not where it was; a guest stays nobody to hostile NPCs");
        return;
    }
    // SAFETY: a byte-verified function entry with no relative instruction in its first 19 bytes; the body forwards to the
    // original and changes only its answer.
    match unsafe { crate::hook::place_retn("guest_body: a player's team", site, gate_team, CallbackOption::None, HookFlags::empty()) } {
        Ok(h) => {
            std::mem::forget(h);
            ARMED.store(true, Ordering::Relaxed);
            log::info!(
                "guest_body: a player's team hooked at {site:#x} (guest_team_as_host {}: taken when a body is made or its type set)",
                if crate::solo_rules::live_guest_team_as_host() { "on" } else { "off" }
            );
        }
        Err(e) => log::error!("guest_body: hooking a player's team failed: {e:?}"),
    }
}

fn gate_team(regs: *mut Registers, ori: usize) -> usize {
    // SAFETY: ilhook entry registers (read only).
    let r = unsafe { &*regs };
    // SAFETY: `ori` is the trampoline of a two-argument (rcx, edx) function answering in al.
    let ori_fn: extern "win64" fn(u64, u64, u64, u64) -> u64 = unsafe { std::mem::transmute(ori) };
    let ret = ori_fn(r.rcx, r.rdx, r.r8, r.r9);
    match catch_unwind(AssertUnwindSafe(|| owner_team(r, ret as u8))) {
        Ok(Some(team)) => usize::from(team),
        _ => ret as usize,
    }
}

/// The team to answer instead of the game's `team`, if another one.
fn owner_team(r: &Registers, team: u8) -> Option<u8> {
    if !crate::solo_rules::live_guest_team_as_host() {
        return None;
    }
    // The object lies on the caller's stack.
    let chr_type = peek::<u32>(r.rcx as usize + ROLE_TYPE);
    let answer = rule::helper_team(chr_type, team);
    if answer == team {
        return None;
    }
    if TEAM_LINES.fetch_add(1, Ordering::Relaxed) < TEAM_LINES_MAX {
        log::info!("guest_body: a helper's body takes team {answer} (the game: {team}; type {chr_type}, role {})", r.rdx as u32);
    }
    Some(answer)
}

/// Per frame (solo_rules' tick): one line when a death kept a guest's runes.
pub fn tick() {
    if !ARMED.load(Ordering::Relaxed) {
        return;
    }
    let man = peek::<usize>(BASE.load(Ordering::Relaxed) + GAME_DATA_MAN_OFFSET);
    if man < 0x10000 {
        return;
    }
    let kept = peek::<u8>(man + RUNES_KEPT);
    if KEPT_BEFORE.swap(kept, Ordering::Relaxed) == 0 && kept != 0 && crate::solo_feel::is_guest() {
        log::info!(
            "guest_body: this guest's death keeps its runes (kind {}: 2 the Sacrificial Twig, else an effect such as its tear)",
            peek::<u32>(man + RUNES_KEPT_KIND)
        );
    }
}
