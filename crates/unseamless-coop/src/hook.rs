//! Typed errors for the low-level OS-hook / code-patch binding layer (`input`, `saves`, `patch`).
//!
//! Every site here shares one caller contract: **log and degrade** (or, for the save-isolation
//! guard, fatal) — never `unwrap`. This enum just replaces the old stringly-typed
//! `Result<(), String>` with named variants so a failure mode is legible at the type level. The
//! `Display` text is what lands in the shared log, so it stays as informative as the old format
//! strings the callers used to build.
//!
//! Also the helpers of the `Retn` hooks that forward stack arguments to the game ([`stack_slots`],
//! [`forward_with_stack`]) and the arity table of every forwarding `Retn` hook ([`RETN_ARITY`]).

use thiserror::Error;

/// A failure while resolving, placing, or probing an OS hook or in-place code patch.
#[derive(Debug, Error)]
pub enum HookError {
    /// A module we need to hook into wasn't loaded (e.g. `dinput8.dll`, `xinput1_4.dll`,
    /// `kernel32.dll`, `user32.dll`).
    #[error("{module} not loaded: {err}")]
    ModuleNotLoaded { module: &'static str, err: windows::core::Error },

    /// `GetModuleHandle(NULL)` for the process base image failed.
    #[error("GetModuleHandle failed: {0}")]
    ModuleHandle(windows::core::Error),

    /// A required export wasn't present in an otherwise-loaded module.
    #[error("{0} not found")]
    ExportNotFound(&'static str),

    /// ilhook couldn't place the detour. `detail` is ilhook's `Debug` form (its error type isn't part
    /// of our public surface, so we capture it as text rather than nesting it).
    #[error("hooking {what}: {detail}")]
    Install { what: String, detail: String },

    /// A DirectInput probe call (`DirectInput8Create` / `CreateDevice`) returned a failing `HRESULT`.
    #[error("{what} failed: {hr:#010x}")]
    DInputProbe { what: String, hr: i32 },

    /// A Win32 memory operation (`VirtualProtect`, …) for an in-place code patch failed.
    #[error(transparent)]
    Win32(#[from] windows::core::Error),
}

// ---- every hook goes through one place (docs/plans/2026-12-08/07-guest-sign-summons-work.md, PORT item 149) -------
//
// `place_retn`, `place_jmp_back` and `place_jmp` are ilhook's `hook_closure_retn`, `hook_closure_jmp_back` and
// `hook_closure_jmp_to_ret` (same closure, options and result) that snapshot the entry's bytes before and after the
// hook and record exactly the bytes that changed, with the game's originals, in `patch::OURS` (so the stolen length
// needs no decoder). Every byte check reads through that record (`patch::code_matches`), so no module's check can read
// a hook of ours as "the game's code differs" (build 24's sign add). A hook on an entry where one of our own hooks
// already sits is refused (one line): ilhook 2.3.0's second trampoline of one entry jumps to itself; the byte checks
// that used to refuse it by reading the first hook's jump now read through it.

/// The bytes snapshot around a hook (ilhook writes a 14-byte jump).
pub(crate) const SNAPSHOT_LEN: usize = 32;
/// The bytes ilhook overwrites at the hooked address.
pub(crate) const HOOK_JUMP_LEN: usize = 14;

/// Our own hook already on the bytes a new hook at `site` would overwrite (pure over the record).
pub(crate) fn hook_in_the_way(ours: &[crate::patch::OurWrite], site: usize) -> Option<String> {
    ours.iter()
        .find(|w| w.kind == crate::patch::WriteKind::Hook && w.site < site + HOOK_JUMP_LEN && site < w.site + w.original.len())
        .map(|w| w.name.clone())
}

/// Before placing a hook: refused (one line) when our own hook sits there.
fn may_hook(name: &str, site: usize) -> bool {
    let other = hook_in_the_way(&crate::patch::OURS.lock().unwrap_or_else(std::sync::PoisonError::into_inner), site);
    match other {
        Some(other) => {
            log::warn!("hook: {name} at {site:#x} not placed: our own hook of {other} already sits there");
            false
        }
        None => true,
    }
}

/// After a hook was placed: record what it changed.
fn record(name: &str, site: usize, before: &[u8; SNAPSHOT_LEN]) {
    let after = crate::patch::live_code::<SNAPSHOT_LEN>(site);
    crate::patch::record_write(name, crate::patch::WriteKind::Hook, site, before, &after);
}

/// ilhook's `hook_closure_retn`, recorded (see the section note). `name` names the hook in the lines.
///
/// # Safety
/// As `ilhook::x64::hook_closure_retn`.
pub(crate) unsafe fn place_retn<'a, T>(
    name: &str,
    site: usize,
    callback: T,
    option: ilhook::x64::CallbackOption,
    flags: ilhook::x64::HookFlags,
) -> Result<ilhook::x64::ClosureHookPoint<'a>, ilhook::HookError>
where
    T: (Fn(*mut ilhook::x64::Registers, usize) -> usize) + Send + Sync + 'a,
{
    if !may_hook(name, site) {
        return Err(ilhook::HookError::InvalidParameter);
    }
    let before = crate::patch::live_code::<SNAPSHOT_LEN>(site);
    // SAFETY: the caller's contract, unchanged.
    let placed = unsafe { ilhook::x64::hook_closure_retn(site, callback, option, flags) };
    if placed.is_ok() {
        record(name, site, &before);
    }
    placed
}

/// ilhook's `hook_closure_jmp_back`, recorded (see the section note).
///
/// # Safety
/// As `ilhook::x64::hook_closure_jmp_back`.
pub(crate) unsafe fn place_jmp_back<'a, T>(
    name: &str,
    site: usize,
    callback: T,
    option: ilhook::x64::CallbackOption,
    flags: ilhook::x64::HookFlags,
) -> Result<ilhook::x64::ClosureHookPoint<'a>, ilhook::HookError>
where
    T: Fn(*mut ilhook::x64::Registers) + Send + Sync + 'a,
{
    if !may_hook(name, site) {
        return Err(ilhook::HookError::InvalidParameter);
    }
    let before = crate::patch::live_code::<SNAPSHOT_LEN>(site);
    // SAFETY: the caller's contract, unchanged.
    let placed = unsafe { ilhook::x64::hook_closure_jmp_back(site, callback, option, flags) };
    if placed.is_ok() {
        record(name, site, &before);
    }
    placed
}

/// ilhook's `hook_closure_jmp_to_ret`, recorded (see the section note).
///
/// # Safety
/// As `ilhook::x64::hook_closure_jmp_to_ret`.
pub(crate) unsafe fn place_jmp<'a, T>(
    name: &str,
    site: usize,
    callback: T,
    option: ilhook::x64::CallbackOption,
    flags: ilhook::x64::HookFlags,
) -> Result<ilhook::x64::ClosureHookPoint<'a>, ilhook::HookError>
where
    T: (Fn(*mut ilhook::x64::Registers, usize) -> usize) + Send + Sync + 'a,
{
    if !may_hook(name, site) {
        return Err(ilhook::HookError::InvalidParameter);
    }
    let before = crate::patch::live_code::<SNAPSHOT_LEN>(site);
    // SAFETY: the caller's contract, unchanged.
    let placed = unsafe { ilhook::x64::hook_closure_jmp_to_ret(site, callback, option, flags) };
    if placed.is_ok() {
        record(name, site, &before);
    }
    placed
}

// ---- forwarding `Retn` hooks (docs/plans/2026-12-06/01-boss-fog-prompts.md, PORT item 107) ----------------------
//
// A `Retn` hook replaces the game function's call: whatever it does, it must call the trampoline with every argument
// the game's callers pass, or the original reads junk for the ones left out. Build 13-21's door probe called the
// action-button region function with five of its seven arguments; its box test then looked up a dummy poly with a junk
// offset, fell back to the asset's origin and never held the player: no boss fog, imp seal or script lever prompt was
// drawn in those builds.

/// The first stack argument at a hooked function's entry: `[rsp]` is the return address and `rsp+8..+0x28` the caller's
/// home space for rcx, rdx, r8 and r9, so argument five is at `rsp+0x28`, six at `+0x30`, seven at `+0x38`.
pub(crate) const FIRST_STACK_ARG: usize = 0x28;

/// The `N` raw 8-byte argument slots from a hooked entry's `rsp+0x28` on, in order, each read through `read` (pure over
/// the reader: the tests give it a fake stack). An `rsp` below 0x10000 gives zeros (ilhook never saves one; a guard).
pub(crate) fn stack_slots_with<const N: usize>(rsp: u64, read: impl Fn(usize) -> u64) -> [u64; N] {
    let mut out = [0u64; N];
    if rsp < 0x10000 {
        return out;
    }
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = read(rsp as usize + FIRST_STACK_ARG + i * 8);
    }
    out
}

/// The `N` stack argument slots of a hooked call, read from its caller's outgoing argument area.
pub(crate) fn stack_slots<const N: usize>(rsp: u64) -> [u64; N] {
    // SAFETY: `rsp` is the entry stack pointer ilhook saved for the hooked call on this very thread; the slots above the
    // return address are the caller's outgoing argument area (at least 0x20 bytes of home space, plus its stack
    // arguments), mapped for as long as the call runs. A slot the caller did not write is still its own frame: readable.
    stack_slots_with(rsp, |addr| unsafe { (addr as *const u64).read_volatile() })
}

/// Call a `Retn` hook's trampoline with the entry's rcx, rdx, r8 and r9 and the given stack slots after them (the
/// game's own values, raw, in order). A float passed on the stack travels as the raw bits of its slot (the callee reads
/// it from memory, so no xmm register is involved). At most 4 stack slots (refused at compile time).
pub(crate) fn forward_with_stack<const N: usize>(r: &ilhook::x64::Registers, ori: usize, slots: &[u64; N]) -> u64 {
    const { assert!(N <= 4, "forward_with_stack forwards at most four stack arguments") };
    type F4 = extern "win64" fn(u64, u64, u64, u64) -> u64;
    type F5 = extern "win64" fn(u64, u64, u64, u64, u64) -> u64;
    type F6 = extern "win64" fn(u64, u64, u64, u64, u64, u64) -> u64;
    type F7 = extern "win64" fn(u64, u64, u64, u64, u64, u64, u64) -> u64;
    type F8 = extern "win64" fn(u64, u64, u64, u64, u64, u64, u64, u64) -> u64;
    let s: &[u64] = slots;
    // SAFETY: `ori` is ilhook's trampoline of the hooked function; it is called with the registers it was entered with
    // and the stack arguments its caller wrote, so the original sees exactly what the game passed.
    unsafe {
        match N {
            0 => std::mem::transmute::<usize, F4>(ori)(r.rcx, r.rdx, r.r8, r.r9),
            1 => std::mem::transmute::<usize, F5>(ori)(r.rcx, r.rdx, r.r8, r.r9, s[0]),
            2 => std::mem::transmute::<usize, F6>(ori)(r.rcx, r.rdx, r.r8, r.r9, s[0], s[1]),
            3 => std::mem::transmute::<usize, F7>(ori)(r.rcx, r.rdx, r.r8, r.r9, s[0], s[1], s[2]),
            _ => std::mem::transmute::<usize, F8>(ori)(r.rcx, r.rdx, r.r8, r.r9, s[0], s[1], s[2], s[3]),
        }
    }
}

/// The number of arguments of an `extern "win64"` function pointer type. A hook that forwards stack arguments with its
/// own transmute names the trampoline's type once (a `type` alias used by that transmute) and exports
/// `<Alias as Arity>::ARGS` next to it, so its [`RETN_ARITY`] row is checked against the signature that really calls the
/// original, not a number copied by hand (review of docs/plans/2026-12-06/01-boss-fog-prompts.md).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) trait Arity {
    const ARGS: usize;
}

macro_rules! arity_of {
    ($n:expr; $($a:ident),*) => {
        impl<R, $($a),*> Arity for extern "win64" fn($($a),*) -> R {
            const ARGS: usize = $n;
        }
    };
}
arity_of!(0;);
arity_of!(1; A);
arity_of!(2; A, B);
arity_of!(3; A, B, C);
arity_of!(4; A, B, C, D);
arity_of!(5; A, B, C, D, E);
arity_of!(6; A, B, C, D, E, F);
arity_of!(7; A, B, C, D, E, F, G);
arity_of!(8; A, B, C, D, E, F, G, H);

/// Every `Retn` hook on a game function whose body calls the trampoline: (module: the hooked function, as its install line
/// names it; arguments the body forwards; arguments the game passes). "Passes" is the larger of what the target's direct callers
/// write and what the target itself reads (its register arguments, stack slots above its home space, float registers):
/// research 2026-12-06, read-only, in PORT item 107. A forwarded count below the passed one leaves the original
/// reading junk (build 13-21's region hook: 5 of 7). `scripts/port/check-source.cjs` reads this table: for the targets
/// it lists it counts the stack stores before each direct call in the executable and fails when a caller passes more
/// than the row forwards. Not covered: the input hooks on OS functions (input.rs) and every `jmp_back` hook (the
/// original runs on with the game's own stack).
///
/// Ties to the code (tests): every stack-forwarding row equals what its body forwards (`4 + REGION_STACK_SLOTS`, or the
/// [`Arity`] of the trampoline type the body transmutes to), and every source file that installs a `Retn` hook on the
/// game has at least one row here. A new hook in a file that already has rows is still only caught by review: add its
/// row (and, when its callers pass stack arguments, its target to the port script's `ARITY_TARGETS`) with the hook.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const RETN_ARITY: &[(&str, usize, usize)] = &[
    // Stack arguments forwarded (checked against every direct caller by the port script).
    ("door_watch: the action-button region", 7, 7),
    ("flag_sync: event flag setter", 6, 6),
    ("coop_messages: co-op message queue (row)", 5, 5),
    ("net_trace: the per-member read", 6, 6),
    ("sign_watch: the NPC sign add", 8, 8),
    ("sign_watch: the sign context", 7, 7),
    // Register arguments only (no target reads a stack slot above its home space).
    ("door_watch: the action-button condition", 4, 3),
    ("coop_messages: co-op message queue (fixed)", 5, 3),
    ("flag_sync: item lot award", 6, 4),
    ("flag_sync: item-lot filter", 2, 2),
    ("flag_sync: direct item give", 6, 3),
    ("flag_sync: flag group rebuild", 6, 1),
    ("flag_sync: the inventory count (hand-ins)", 6, 2),
    ("boss_rules: death sequence start", 3, 3),
    ("boss_rules: death step (host)", 4, 2),
    ("boss_rules: death step (guest)", 4, 3),
    ("boss_rules: rune add", 4, 3),
    // The condition-group caller passes three (the condition, a scratch pointer, the asking event).
    ("party_view: the region test", 4, 3),
    // Spec 2026-12-28/04: the immediate region test (rcx event, rdx &entity, r8 &region, r9b side; on the stack an f32 count
    // and a byte "ratio"); al answers.
    ("party_view: the region test now", 6, 6),
    // Spec 2026-12-28/05: the dead, HP and HP rate conditions, asked as the region test is.
    ("party_view: the dead test", 4, 3),
    ("party_view: the HP test", 4, 3),
    ("party_view: the HP rate test", 4, 3),
    // Spec 2026-12-08/04: the dispatcher passes rcx, xmm1 (forwarded as an f32 in the second position) and r8; the
    // prompt check and the skip take rcx and rdx.
    ("boss_intro: the bank-2002 handler", 4, 3),
    ("boss_intro: the skip prompt check", 4, 2),
    ("boss_intro: the skip request", 4, 2),
    ("cutscene_watch: the end wait's area chain", 2, 2),
    ("cutscene_watch: the cutscene end wait (world ready)", 1, 1),
    // Spec 2026-12-09b/11: the bank 2000 handler (the dispatcher passes rcx, rdx, r8, as to the 2004 handler).
    ("draw_watch: the bank 2000 handler", 4, 3),
    ("draw_watch: the bank 2004 handler", 4, 3),
    ("draw_watch: the bank 2005 handler", 4, 3),
    ("draw_watch: the bank 2006 handler", 4, 3),
    ("draw_watch: the bank 2012 handler", 4, 3),
    ("ending: the ending check", 4, 1),
    // The session manager's 67 ms timer check (a leaf reading rcx only; docs/plans/2026-12-07/03-fast-enemy-sync.md).
    ("enemy_sync: the enemy sync timer check", 4, 1),
    // The damage modules' parry test (rcx, rdx, r8; a bool in al; docs/plans/2026-12-08/05-one-parry-verdict.md).
    ("parry_sole: enemy slot 9 (parry test)", 3, 3),
    ("boot volume: the settings copy", 4, 2),
    ("grace_map: the map pin open test", 1, 1),
    ("instant_leave: OnLeave_Limit", 4, 3),
    // Spec 2026-12-28/14: rcx a role row on the caller's stack, edx the role; al answers.
    ("guest_body: a player's team", 4, 2),
    ("items_both: the map pickup", 4, 1),
    ("objact_watch: the ObjAct finder", 4, 1),
    ("objact_watch: the ObjAct reach test", 4, 2),
    ("objact_watch: the ObjAct press check", 4, 2),
    ("pad_glyphs: the glyph name getter", 4, 2),
    ("pad_glyphs: the prompt-device row's selection callback", 4, 3),
    ("pad_glyphs: the prompt-device row's find", 4, 2),
    ("pseudo_multi: ceremony start (log)", 4, 3),
    ("pseudo_multi: ceremony finish (log)", 4, 3),
    ("pseudo_multi: team-join read (log)", 4, 1),
    ("pseudo_multi: NPC host registered (log)", 4, 1),
    ("pseudo_multi: ceremony cleanup (log)", 4, 1),
    ("quest_watch: the flag mode switch", 4, 2),
    ("session_items: goods name", 4, 2),
    ("session_items: goods name (no fallback)", 4, 2),
    ("session_items: goods info", 4, 2),
    ("session_items: goods caption", 4, 2),
    // Hooked after its null test (the stack is the entry's): the sign manager and the sign.
    ("sign_watch: the summon from a sign", 4, 2),
    // Reached only by the 2003[82] thunk's tail jump (no direct caller): the sign manager and &entity.
    ("sign_watch: the sign delete", 4, 2),
    ("solo_feel: the menu slot check", 1, 0),
    ("solo_rules: world multiplay-state condition", 4, 1),
    ("solo_rules: phantom look", 4, 1),
    ("solo_rules: wander-ghost test", 4, 1),
    ("solo_rules: send all phantoms home", 4, 3),
    ("solo_rules: co-op client count", 4, 1),
    ("solo_rules: character type condition", 4, 1),
    ("solo_rules: condition log: client type count", 4, 1),
    ("solo_rules: condition log: is my world", 4, 1),
    ("solo_rules: condition log: is my world (immediate)", 4, 2),
    ("solo_rules: condition log: map owner", 4, 3),
    ("solo_rules: condition log: story rest distance", 4, 1),
    ("solo_rules: condition log: story rest counter", 4, 3),
    ("solo_rules: this game's own session id", 4, 2),
    ("solo_rules: rest respawn wait", 4, 2),
    ("solo_rules: warp core (a guest stays in the session)", 4, 0),
    ("solo_rules: talk question log", 4, 3),
    ("solo_rules: grace usable for a guest", 4, 3),
    ("solo_rules: grace log: usable", 4, 1),
    ("solo_rules: grace log: level", 4, 1),
    ("solo_rules: go-home wrapper", 4, 0),
    // The Lua dispatcher passes three (state, event context, params); the bodies forward the four registers.
    ("boss_clear: the return handler (BlockClear2_3)", 4, 3),
    ("boss_clear: the leave action (BlockClear_LeaveAction1)", 4, 3),
    // The float argument travels in xmm1 (forwarded as an f32 in the second position).
    ("spectate_hud: the HUD gauge fill", 4, 3),
    ("spirit_share: the spirit share create read", 4, 2),
    // Spec 2026-12-09/03 (PORT item 160): the 0x4E reader's element check, rcx only (a probe: the answer is unchanged).
    ("spirit_share: the 0x4E element check (log)", 1, 1),
    // Spec 2026-12-09b/12 (PORT item 181): the 0x4E reader (rcx, rdx: its output list) and its per-element parse (rcx
    // the element, rdx the stream), log only; the WorldChrMan spirit step (rcx = WorldChrMan) runs the fallback creates.
    ("spirit_share: the 0x4E reader (log)", 4, 2),
    ("spirit_share: the 0x4E parse (log)", 4, 2),
    ("spirit_share: the spirit create step", 4, 1),
    ("stay_connected: leave_session (site A)", 4, 1),
    ("travel: the follow dialog's text lookup", 2, 2),
    // The float argument travels in xmm2 (forwarded as an f32 in the third position); the game passes rcx, edx, xmm2.
    ("talk_sync: talk command 129 (dismiss)", 4, 3),
    // The grace talk character's placement `(controller, &position, &orientation)`: three registers, no stack or float
    // argument; its single caller (Create) ignores al (spec 2026-12-08/08 research R-b, PORT item 150). The body forwards
    // the four registers (r9 inert).
    ("melina_mirror: grace talk character placement", 4, 3),
];

/// The arguments one row of [`RETN_ARITY`] forwards, by hook name.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn retn_forwards(name: &str) -> Option<usize> {
    RETN_ARITY.iter().find(|(n, _, _)| *n == name).map(|(_, forwarded, _)| *forwarded)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// A fake stack: the key at +0x28, a dword 0 at +0x30 and the bits of 1.0f32 at +0x38 come back raw and in order.
    #[test]
    fn stack_slots_come_from_28_30_38_in_order() {
        let mut stack = [0u64; 16];
        stack[FIRST_STACK_ARG / 8] = 0x1234;
        stack[FIRST_STACK_ARG / 8 + 1] = 0;
        stack[FIRST_STACK_ARG / 8 + 2] = 0x3F80_0000;
        let rsp = stack.as_ptr() as u64;
        let fake = |addr: usize| stack[(addr - rsp as usize) / 8];
        assert_eq!(stack_slots_with::<3>(rsp, fake), [0x1234, 0, 0x3F80_0000]);
        // The real reader gives the same from the same memory (our own stack array).
        assert_eq!(stack_slots::<3>(rsp), [0x1234, 0, 0x3F80_0000]);
        // No slots, and a null rsp: nothing is read.
        assert_eq!(stack_slots_with::<0>(rsp, |_| panic!("read")), [0u64; 0]);
        assert_eq!(stack_slots_with::<3>(0, |_| panic!("read")), [0, 0, 0]);
        assert_eq!(f32::from_bits(stack_slots::<3>(rsp)[2] as u32), 1.0);
    }

    /// Every forwarding `Retn` hook passes the original at least what the game passes it, and each hook is listed once.
    #[test]
    fn every_forwarding_retn_hook_passes_what_its_callers_pass() {
        for (name, forwarded, passed) in RETN_ARITY {
            assert!(forwarded >= passed, "{name} forwards {forwarded} arguments, the game passes {passed}");
            assert!(*forwarded <= 8, "{name}: forward_with_stack forwards at most 8");
            assert_eq!(RETN_ARITY.iter().filter(|(n, _, _)| n == name).count(), 1, "{name} listed twice");
        }
        // The region hook's row is what its body forwards: the four registers and its three stack slots.
        assert_eq!(retn_forwards("door_watch: the action-button region"), Some(4 + crate::door_watch::REGION_STACK_SLOTS));
        assert_eq!(retn_forwards("nothing"), None);
    }

    /// The rows of the hooks that forward stack arguments with their own transmute are the arity of the trampoline type
    /// that transmute uses, not numbers copied by hand: a body changed to forward fewer fails here.
    #[test]
    fn the_stack_forwarding_rows_are_what_their_bodies_forward() {
        let tied = [
            ("door_watch: the action-button region", 4 + crate::door_watch::REGION_STACK_SLOTS),
            ("flag_sync: event flag setter", crate::flag_sync::CALL_ORIGINAL_FORWARDS),
            ("flag_sync: item lot award", crate::flag_sync::CALL_ORIGINAL_FORWARDS),
            ("flag_sync: direct item give", crate::flag_sync::CALL_ORIGINAL_FORWARDS),
            ("flag_sync: flag group rebuild", crate::flag_sync::CALL_ORIGINAL_FORWARDS),
            ("flag_sync: the inventory count (hand-ins)", crate::flag_sync::CALL_ORIGINAL_FORWARDS),
            ("coop_messages: co-op message queue (row)", crate::coop_messages::CALL_ORIGINAL_FORWARDS),
            ("coop_messages: co-op message queue (fixed)", crate::coop_messages::CALL_ORIGINAL_FORWARDS),
            ("net_trace: the per-member read", crate::net_trace::READ_FORWARDS),
            ("party_view: the region test", crate::party_view::CALL_ORIGINAL_FORWARDS),
            ("party_view: the region test now", 4 + crate::party_view::NOW_STACK_SLOTS),
            ("party_view: the dead test", crate::party_view::CALL_ORIGINAL_FORWARDS),
            ("party_view: the HP test", crate::party_view::CALL_ORIGINAL_FORWARDS),
            ("party_view: the HP rate test", crate::party_view::CALL_ORIGINAL_FORWARDS),
            ("sign_watch: the NPC sign add", 4 + crate::sign_watch::ADD_STACK_SLOTS),
            ("talk_sync: talk command 129 (dismiss)", crate::talk_sync::DISMISS_FORWARDS),
            ("sign_watch: the sign context", 4 + crate::sign_watch::CONTEXT_STACK_SLOTS),
            ("parry_sole: enemy slot 9 (parry test)", <crate::parry_sole::Slot9Fn as Arity>::ARGS),
            ("spirit_share: the 0x4E element check (log)", <crate::spirit_share::BlockCheckFn as Arity>::ARGS),
            ("melina_mirror: grace talk character placement", crate::melina_mirror::PLACE_FORWARDS),
        ];
        for (name, body) in tied {
            assert_eq!(retn_forwards(name), Some(body), "{name}: the row says one count, the body forwards {body}");
        }
        // Every row whose callers pass a stack argument is one of the tied rows.
        for (name, _, passed) in RETN_ARITY {
            assert!(*passed <= 4 || tied.iter().any(|(n, _)| n == name), "{name}: callers pass {passed}, the row is not tied to its body");
        }
        // The trait counts what it is given.
        assert_eq!(<extern "win64" fn() as Arity>::ARGS, 0);
        assert_eq!(<extern "win64" fn(u64, u32, u8) -> u64 as Arity>::ARGS, 3);
        assert_eq!(<extern "win64" fn(u64, u64, u64, u64, u64, u64, u64, u64) -> u64 as Arity>::ARGS, 8);
    }

    /// The module a row belongs to (the part before ": ", spaces as underscores: "boot volume" is boot_volume.rs).
    fn row_module(name: &str) -> String {
        name.split(": ").next().unwrap_or("").replace(' ', "_")
    }

    /// Whether a source line installs a `Retn` hook (not a comment, not the helpers' own definitions).
    fn installs_retn(line: &str) -> bool {
        let line = line.trim_start();
        !line.starts_with("//")
            && !line.contains("fn install_retn")
            && !line.contains("fn install_probe_retn")
            && !line.contains("fn place_retn")
            && (line.contains("hook_closure_retn(")
                || line.contains("place_retn(")
                || line.contains("install_retn(")
                || line.contains("install_probe_retn("))
    }

    /// Every source file that installs a `Retn` hook on a game function has rows in [`RETN_ARITY`] (by its file name or its
    /// module folder), and every row's module installs one: a new file of hooks cannot be added without its rows.
    /// input.rs hooks OS functions (out of scope) and this file holds no install.
    #[test]
    fn every_file_that_installs_a_retn_hook_has_arity_rows() {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).expect("src folder").flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    out.push(path);
                }
            }
        }
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        walk(&src, &mut files);
        let modules: HashSet<String> = RETN_ARITY.iter().map(|(name, _, _)| row_module(name)).collect();
        let mut installing = HashSet::new();
        for path in files {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
            if stem == "hook" || stem == "input" {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("source file");
            if !text.lines().any(installs_retn) {
                continue;
            }
            let folder = path.parent().and_then(|p| p.file_name()).and_then(|s| s.to_str()).unwrap_or("").to_string();
            let module = [stem, folder].into_iter().find(|m| modules.contains(m));
            assert!(module.is_some(), "{} installs a Retn hook but hook.rs RETN_ARITY has no row for it", path.display());
            installing.extend(module);
        }
        for module in &modules {
            assert!(installing.contains(module), "RETN_ARITY rows for {module}, but no source file of that name installs a Retn hook");
        }
        assert!(installs_retn("    install_retn(\"x\", site, &P, body);"));
        assert!(!installs_retn("// hook_closure_retn(site, body)"));
        assert!(!installs_retn("fn install_retn(name: &str, site: usize) {"));
        assert!(installs_retn("    match unsafe { crate::hook::place_retn(\"x\", site, body, o, f) } {"));
    }

    /// A hook's record holds exactly the bytes ilhook's jump changed (a jump byte equal to the game's is not one of
    /// them), each with the game's own byte; the bytes after the jump are not recorded.
    #[test]
    fn only_the_changed_bytes_are_recorded() {
        let site = 0x1_4060_ba50;
        let before: [u8; SNAPSHOT_LEN] = std::array::from_fn(|i| 0x40 + i as u8);
        let mut after = before;
        after[..HOOK_JUMP_LEN].copy_from_slice(&[0xFF, 0x25, 0, 0, 0, 0, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0, 0]);
        // The jump's byte 6 happens to equal the game's byte there.
        after[6] = before[6];
        let ranges = crate::patch::new_ranges(&[], site, &before, &after);
        assert_eq!(ranges, vec![(site, before[..6].to_vec()), (site + 7, before[7..HOOK_JUMP_LEN].to_vec())]);
        assert_eq!(ranges.iter().map(|(_, b)| b.len()).sum::<usize>(), HOOK_JUMP_LEN - 1);
        // Nothing changed: nothing recorded.
        assert!(crate::patch::new_ranges(&[], site, &before, &before).is_empty());
        // A second hook on the same entry (or one whose jump would reach into it) is in the way; one past it is not.
        let ours: Vec<crate::patch::OurWrite> = ranges
            .into_iter()
            .map(|(at, original)| crate::patch::OurWrite { name: "first".into(), kind: crate::patch::WriteKind::Hook, site: at, original })
            .collect();
        assert_eq!(hook_in_the_way(&ours, site).as_deref(), Some("first"));
        assert_eq!(hook_in_the_way(&ours, site - 13).as_deref(), Some("first"));
        assert_eq!(hook_in_the_way(&ours, site + 13).as_deref(), Some("first"));
        assert_eq!(hook_in_the_way(&ours, site + 14), None);
        assert_eq!(hook_in_the_way(&ours, site - 14), None);
        // A patch is never "in the way" of a hook.
        let patch = [crate::patch::OurWrite { name: "p".into(), kind: crate::patch::WriteKind::Patch, site, original: vec![0x74] }];
        assert_eq!(hook_in_the_way(&patch, site), None);
    }

    /// forward_with_stack calls the trampoline with the four registers and the slots after them, unchanged (a local
    /// `extern "win64"` function stands in for the trampoline).
    #[test]
    fn the_trampoline_gets_every_argument_unchanged() {
        extern "win64" fn seven(a: u64, b: u64, c: u64, d: u64, e: u64, f: u64, g: u64) -> u64 {
            assert_eq!((a, b, c, d), (1, 2, 3, 4));
            assert_eq!((e, f, g), (0x1234, 0, 0x3F80_0000));
            0xAB
        }
        extern "win64" fn four(a: u64, b: u64, c: u64, d: u64) -> u64 {
            a + b + c + d
        }
        // SAFETY: a zeroed register block is a valid `Registers` (plain integers).
        let mut r: ilhook::x64::Registers = unsafe { std::mem::zeroed() };
        r.rcx = 1;
        r.rdx = 2;
        r.r8 = 3;
        r.r9 = 4;
        let seven = seven as extern "win64" fn(u64, u64, u64, u64, u64, u64, u64) -> u64 as usize;
        let four = four as extern "win64" fn(u64, u64, u64, u64) -> u64 as usize;
        assert_eq!(forward_with_stack(&r, seven, &[0x1234, 0, 0x3F80_0000]), 0xAB);
        assert_eq!(forward_with_stack(&r, four, &[]), 10);
    }
}
