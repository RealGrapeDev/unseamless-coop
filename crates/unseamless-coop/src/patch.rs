//! AOB scan + in-place code patch over the **live game image**. For the handful of features that
//! have no typed SDK field to write — the only lever is to find the relevant machine code and edit
//! it (typically NOP a conditional branch so the game falls through a gate). The first consumer is
//! skip-intros (`app::install` NOPs the boot/title logo gate); future ones (offline-popup trigger
//! suppression) reuse `nop_landmark` / `apply_named`. Design notes: `docs/CODE-PATCHING.md`.
//!
//! All the machinery is already on the tree: pelite's masked AOB scanner (the PE parser the SDK
//! uses for its RVA work), `Program::current()` over the mapped exe, and the `windows` crate for
//! page protection. No new transport, no new hooking lib.
//!
//! ## Lifetime & safety (mirrors the task-handle invariants — see AGENTS.md)
//! A code patch is **applied once, at install, on the init thread, and never undone**:
//! - Not in `DllMain` (loader-lock hazard) — it runs inside `app::install` on the init thread.
//! - Safety comes from running *before the patched code path is first taken* (the logo gate hasn't
//!   fired at install) and from the edit being a self-contained instruction rewrite, not a
//!   cross-thread state mutation. A future patch targeting a hot path must be reasoned about per-site.
//! - No `DLL_PROCESS_DETACH` restore: the DLL stays resident (registered tasks point into our
//!   image), so there's no unload path to restore from — exactly like `mem::forget`-ing a task handle.
//!
//! ## Fail-safe locating
//! We AOB-scan rather than hardcode a VA even though we version-pin: a stale offset fails *silent and
//! dangerous* (patches the wrong byte → corrupt code), while a scan fails *loud and safe* (no match →
//! we skip the feature, log, and the game runs unmodded). That maps onto our degrade-and-notify error
//! policy. The pin still earns its keep: it guarantees one known game build, so the patterns can be
//! tight and specific.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use fromsoftware_shared::program::Program;
use pelite::pattern::Atom;
use pelite::pe64::Pe;

use crate::hook::HookError;

// ---- the mod's own code writes (docs/plans/2026-12-08/07-guest-sign-summons-work.md, PORT item 149) ----------------
//
// Build 24's sign module hooked the sign add and then byte-checked the same entry: it read its own hook's jump as "the
// game's code differs" and switched every gold-sign call off for the session on both PCs. Every write the mod makes to
// the game's code is recorded here (hooks by `hook::place_*`, byte patches by `apply_named` / `overwrite_landmark` /
// `nop_landmark` / `record_write`), and every byte check reads through it: `code_matches` compares against live memory
// with the recorded originals laid over it, so no module's check can read another module's (or its own) hook or patch
// as a game difference, whatever the install order.

/// What placed one recorded range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WriteKind {
    Hook,
    Patch,
}

impl WriteKind {
    pub(crate) fn text(self) -> &'static str {
        match self {
            WriteKind::Hook => "hook",
            WriteKind::Patch => "patch",
        }
    }
}

/// One range of the game's code this mod changed: where, the bytes the game had there, and who wrote them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OurWrite {
    pub(crate) name: String,
    pub(crate) kind: WriteKind,
    pub(crate) site: usize,
    pub(crate) original: Vec<u8>,
}

/// Every range the mod changed, appended when a hook or a patch is placed (install time, and the few runtime toggles of
/// the mod's own patch bytes), never removed: a range later written back to the game's bytes keeps reading right
/// (its originals are those bytes). A byte already recorded is never recorded again, so a toggle adds nothing.
pub(crate) static OURS: Mutex<Vec<OurWrite>> = Mutex::new(Vec::new());

fn ours() -> MutexGuard<'static, Vec<OurWrite>> {
    OURS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lay the recorded originals over `bytes`, read at `site` (pure).
pub(crate) fn overlay(ours: &[OurWrite], site: usize, bytes: &mut [u8]) {
    for w in ours {
        for (k, b) in w.original.iter().enumerate() {
            let at = w.site + k;
            if at >= site && at - site < bytes.len() {
                bytes[at - site] = *b;
            }
        }
    }
}

/// The recorded range holding `addr`, if any (pure).
pub(crate) fn owner_at(ours: &[OurWrite], addr: usize) -> Option<&OurWrite> {
    ours.iter().find(|w| addr >= w.site && addr - w.site < w.original.len())
}

/// The ranges a write leaves to record (pure): the bytes at `site` that changed from `before` to `after`, each with the
/// game's own byte (`before` read through the recorded originals, so a hook over an earlier patch keeps the game's
/// byte, not the patch's), in runs of adjacent bytes. A byte already recorded is left out (its original is known).
pub(crate) fn new_ranges(ours: &[OurWrite], site: usize, before: &[u8], after: &[u8]) -> Vec<(usize, Vec<u8>)> {
    let mut original = before.to_vec();
    overlay(ours, site, &mut original);
    let mut out: Vec<(usize, Vec<u8>)> = Vec::new();
    for k in 0..before.len().min(after.len()) {
        let at = site + k;
        if after[k] == original[k] || owner_at(ours, at).is_some() {
            continue;
        }
        match out.last_mut() {
            Some((start, bytes)) if *start + bytes.len() == at => bytes.push(original[k]),
            _ => out.push((at, vec![original[k]])),
        }
    }
    out
}

/// Record a write the mod just made at `site` (`before` and `after`: the bytes there around it). Returns how many
/// bytes were newly recorded.
pub(crate) fn record_write(name: &str, kind: WriteKind, site: usize, before: &[u8], after: &[u8]) -> usize {
    let mut ours = ours();
    let ranges = new_ranges(&ours, site, before, after);
    let span = ranges.first().map(|(at, _)| *at).zip(ranges.last().map(|(at, b)| at + b.len()));
    let count = ranges.len();
    let mut n = 0;
    for (at, original) in ranges {
        n += original.len();
        ours.push(OurWrite { name: name.to_string(), kind, site: at, original });
    }
    drop(ours);
    // Review of spec 07 (PORT item 149's audit list): one line per write the mod makes to the game's code, at install
    // (and the first time a runtime toggle changes a byte), so every session's log holds the exact list of our own
    // hooks and patches with their sites and lengths.
    if let Some((start, end)) = span {
        log::info!("patch: recorded our own {} of {name} at {site:#x} ({n} bytes in {count} range(s), {start:#x}..{end:#x})", kind.text());
    }
    n
}

/// A byte check's verdict over live bytes with the recorded originals laid over them (pure).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Check {
    Matches,
    /// The first differing byte, and the recorded write holding it (a check whose expected bytes are not the game's).
    Differs { at: usize, ours: Option<(String, WriteKind)> },
}

pub(crate) fn check(ours: &[OurWrite], site: usize, live: &[u8], expected: &[u8]) -> Check {
    let mut seen = live.to_vec();
    overlay(ours, site, &mut seen);
    match (0..expected.len()).find(|&i| seen.get(i) != Some(&expected[i])) {
        None => Check::Matches,
        Some(i) => Check::Differs { at: site + i, ours: owner_at(ours, site + i).map(|w| (w.name.clone(), w.kind)) },
    }
}

/// The verdict of a check whose live bytes already match (pure): a match, with no registry read; else `slow` (the
/// overlay under the registry's lock).
pub(crate) fn check_lazy(live_matches: bool, slow: impl FnOnce() -> Check) -> Check {
    if live_matches { Check::Matches } else { slow() }
}

/// Lines naming our own write under a failed check (a few a session).
static OWN_LINES: AtomicU32 = AtomicU32::new(0);
const OWN_LINES_MAX: u32 = 20;

/// `len` live bytes of the mapped image at `site` (zeros for an address below 0x10000).
fn read_live(site: usize, len: usize) -> Vec<u8> {
    if site < 0x10000 {
        return vec![0; len];
    }
    // SAFETY: reads of the mapped image's .text at charted addresses (function entries, call sites, landmarks).
    (0..len).map(|i| unsafe { ((site + i) as *const u8).read_volatile() }).collect()
}

/// The game's own `N` bytes at `site`: live memory with every recorded original laid over it (a call instruction's
/// bytes, a site byte), zeros below 0x10000.
pub(crate) fn code_bytes<const N: usize>(site: usize) -> [u8; N] {
    let mut out = [0u8; N];
    out.copy_from_slice(&read_live(site, N));
    overlay(&ours(), site, &mut out);
    out
}

/// The game's own bytes at `site` as a list (for a log line naming what a check saw).
pub(crate) fn code_view(site: usize, len: usize) -> Vec<u8> {
    let mut out = read_live(site, len);
    overlay(&ours(), site, &mut out);
    out
}

/// The `N` bytes at `site` as they are now, our own writes included: only for the checks that must see a hook's jump
/// (a hook refused on an entry another hook owns) or the current state of one of the mod's own toggled bytes.
pub(crate) fn live_code<const N: usize>(site: usize) -> [u8; N] {
    let mut out = [0u8; N];
    out.copy_from_slice(&read_live(site, N));
    out
}

/// [`live_code`] as a list (the bytes before one of the mod's own writes, for [`record_write`]).
pub(crate) fn live_view(site: usize, len: usize) -> Vec<u8> {
    read_live(site, len)
}

/// The target of the game's own direct call (`E8 rel32`) at `site`, or None when the game's byte there is not `E8`.
pub(crate) fn call_target(site: usize) -> Option<usize> {
    let b = code_bytes::<5>(site);
    (b[0] == 0xE8).then(|| (site + 5).wrapping_add_signed(i32::from_le_bytes([b[1], b[2], b[3], b[4]]) as isize))
}

/// Overwrite `bytes.len()` bytes at `addr` in the live image: VirtualProtect → write → restore →
/// FlushInstructionCache. Returns the bytes that were there before (for logging/diagnostics only —
/// we do **not** keep them to restore; patches are permanent, see the module docs).
///
/// # Safety
/// `addr` must point at `bytes.len()` valid bytes inside the loaded game image (e.g. a site
/// validated by [`nop_landmark`]). Must run on the init thread at install, before the patched code
/// path first executes.
///
/// `name` names the patch in the registry of the mod's own writes ([`OURS`]): the bytes it changes are recorded with
/// the game's originals, so every byte check reads through them (spec 07, PORT item 149). A write over one of our own
/// hooks is refused (one warn line). It replaces `apply(addr, bytes)` (spec 07): every caller names its patch.
pub unsafe fn apply_named(name: &str, addr: *mut u8, bytes: &[u8]) -> Result<Vec<u8>, HookError> {
    if let Some(detail) = write_refused(addr as usize, bytes.len()) {
        log::warn!("patch: {name} at {:#x} not written: {detail}", addr as usize);
        return Err(HookError::Install { what: name.to_string(), detail });
    }
    let written = unsafe { write_code(addr, bytes) }?;
    record_write(name, WriteKind::Patch, addr as usize, &written, bytes);
    Ok(written)
}

/// Our own hook on any of the `len` bytes at `site` (pure over the record): a patch never goes over a hook's jump (a
/// byte check before it reads through the hook now, so it would no longer stop such a write).
pub(crate) fn hook_under(ours: &[OurWrite], site: usize, len: usize) -> Option<String> {
    ours.iter()
        .find(|w| w.kind == WriteKind::Hook && w.site < site + len && site < w.site + w.original.len())
        .map(|w| w.name.clone())
}

/// Why a code write of `len` bytes at `site` is refused, if it is (our own hook sits there).
pub(crate) fn write_refused(site: usize, len: usize) -> Option<String> {
    hook_under(&ours(), site, len).map(|other| format!("our own hook of {other} already sits there"))
}

/// The write itself (VirtualProtect, copy, restore, flush): returns the bytes that were there.
unsafe fn write_code(addr: *mut u8, bytes: &[u8]) -> Result<Vec<u8>, HookError> {
    use windows::Win32::System::Diagnostics::Debug::FlushInstructionCache;
    use windows::Win32::System::Memory::{
        PAGE_EXECUTE_READWRITE, PAGE_PROTECTION_FLAGS, VirtualProtect,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;

    let len = bytes.len();
    let original = unsafe { std::slice::from_raw_parts(addr, len).to_vec() };
    unsafe {
        // 1. Make the page(s) writable, remembering the old protection. VirtualProtect rounds to
        //    whole pages, so a sub-page (addr, len) — even one straddling a boundary — is covered.
        //    This is the only failure that means *nothing happened*, so propagate it: the page is
        //    untouched and the patch never started.
        let mut old = PAGE_PROTECTION_FLAGS(0);
        VirtualProtect(addr.cast(), len, PAGE_EXECUTE_READWRITE, &mut old)?;
        // 2. Write the replacement bytes. From here the patch is committed.
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), addr, len);
        // 3. Restore the original protection (don't leave the page RWX). The write already landed, so
        //    a restore failure is logged, not propagated — returning Err for an already-applied patch
        //    would be a misleading "write failed", and must not skip the flush below.
        let mut restored = PAGE_PROTECTION_FLAGS(0);
        if let Err(e) = VirtualProtect(addr.cast(), len, old, &mut restored) {
            log::warn!("patch: could not restore page protection after write: {e}");
        }
        // 4. Flush the i-cache so the CPU re-fetches the patched bytes (required by contract even
        //    though x86 is largely coherent; a near-no-op under Wine but cheap insurance). Always run.
        if let Err(e) = FlushInstructionCache(GetCurrentProcess(), Some(addr.cast()), len) {
            log::warn!("patch: FlushInstructionCache failed: {e}");
        }
    }
    Ok(original)
}

/// Resolve a patch site *relative to a stable landmark*: scan for the unique `landmark`, step
/// `offset` bytes to the site (in RVA space, so `rva_to_va` bounds-checks it against the mapped image
/// — we never form a wild pointer), and verify the byte there equals `expect`. Returns the live site
/// pointer, or `None` (logged) on any failure: no/ambiguous match, out-of-range site, or wrong
/// opcode. Used by [`overwrite_landmark`] / [`nop_landmark`] to place the boot-flow code patches.
/// (`session_probe`'s hooks resolve their charted entries by fixed offset from the exe base instead,
/// not through this AOB path.)
/// Whether the game's code at `site` reads `expected` (a function entry check before hooking or calling it): live
/// memory with the recorded originals of every hook and patch this mod placed laid over it, so our own writes never
/// read as a game difference (spec 07). A difference inside one of our own ranges names it in one line.
///
/// Fast path (review of spec 07: `flag_sync::flag_value` checks the flag getter inside the game's flag-setter hook, on
/// every flag a script sets): the live bytes are compared first, byte by byte with no allocation and no lock; only a
/// live difference takes the registry's lock and the overlay. A live match is read as a match: every recorded byte
/// differs from its original only while our own write sits there, and no check expects our own written bytes (the
/// checks that must see a jump use [`live_code`]).
pub(crate) fn code_matches(site: usize, expected: &[u8]) -> bool {
    if site < 0x10000 {
        return false;
    }
    // SAFETY: reads of the mapped image's .text at charted addresses, as `read_live`.
    let live_matches = (0..expected.len()).all(|i| unsafe { ((site + i) as *const u8).read_volatile() } == expected[i]);
    let verdict = check_lazy(live_matches, || {
        let live = read_live(site, expected.len());
        check(&ours(), site, &live, expected)
    });
    match verdict {
        Check::Matches => true,
        Check::Differs { at, ours } => {
            if let Some((name, kind)) = ours
                && OWN_LINES.fetch_add(1, Ordering::Relaxed) < OWN_LINES_MAX
            {
                log::warn!("patch: the code at {site:#x} differs at {at:#x}: our own {} of {name} sits there", kind.text());
            }
            false
        }
    }
}

/// Field `offset` of the game object at `obj`, or the default when there is no object (`obj` below 0x10000).
/// 2026-12-03 (test 1): a read of `[null + 0x1e538]` passed the old "address below 0x10000" guard, because the
/// offset alone is above it, and crashed the guest during a reload. Read fields through this.
pub(crate) fn field<T: Copy + Default>(obj: usize, offset: usize) -> T {
    if obj < 0x10000 {
        return T::default();
    }
    match obj.checked_add(offset) {
        // SAFETY: callers pass a live game object and the offset of one of its fields.
        Some(addr) => unsafe { (addr as *const T).read_volatile() },
        None => T::default(),
    }
}

pub(crate) fn resolve_landmark(name: &str, landmark: &[Atom], offset: isize, expect: u8) -> Option<*mut u8> {
    let program = Program::current();
    let mut save = [0u32; 1]; // pelite writes the unique match-start RVA into the implicit Save(0)
    if !program.scanner().finds_code(landmark, &mut save) {
        // finds_code is false on zero OR multiple matches, so a too-loose landmark fails safe here.
        log::warn!("patch '{name}': landmark not found or not unique; feature disabled this session");
        return None;
    }
    let Ok(site_rva) = u32::try_from(i64::from(save[0]) + offset as i64) else {
        log::warn!("patch '{name}': patch site (match {:#X} {offset:+}) out of range; skipping", save[0]);
        return None;
    };
    let Some(site) = program.rva_to_va(site_rva).ok().map(|va| va as usize as *mut u8) else {
        log::warn!("patch '{name}': patch site RVA {site_rva:#X} not in the loaded image; skipping");
        return None;
    };
    // Guard against AOB drift landing on the wrong instruction: the byte must be what we expect (the game's own byte:
    // read through the mod's recorded writes).
    let actual = code_bytes::<1>(site as usize)[0];
    if actual != expect {
        log::warn!(
            "patch '{name}': site byte {actual:#04X} != expected {expect:#04X} (AOB drift?); skipping"
        );
        return None;
    }
    Some(site)
}

/// Locate a patch site relative to a unique `landmark` (see [`resolve_landmark`]) and overwrite
/// `replacement.len()` bytes there — the general code-patch primitive (e.g. write a `0xC3` `ret` at a
/// function entry to neuter it). Returns whether it applied. Every failure path leaves the game
/// unmodded and logs why: degrade, never abort.
///
/// Safe to call where it's sound to patch (init thread at install, before the patched path runs): the
/// site is bounds-checked and the `expect` byte verified before any write.
pub fn overwrite_landmark(
    name: &str,
    landmark: &[Atom],
    offset: isize,
    expect: u8,
    replacement: &[u8],
) -> bool {
    let Some(site) = resolve_landmark(name, landmark, offset, expect) else {
        return false;
    };
    match unsafe { apply_named(name, site, replacement) } {
        Ok(orig) => {
            log::info!("patched '{name}': {orig:02X?} -> {replacement:02X?}");
            true
        }
        Err(e) => {
            log::error!("patch '{name}' write failed: {e}");
            false
        }
    }
}

/// Overwrite `count` bytes at a landmark-relative site with `0x90` (NOP) — the common case for
/// neutering a short conditional jump (e.g. the skip-intros boot-logo gate). Thin wrapper over
/// [`overwrite_landmark`].
pub fn nop_landmark(name: &str, landmark: &[Atom], offset: isize, expect: u8, count: usize) -> bool {
    overwrite_landmark(name, landmark, offset, expect, &vec![0x90u8; count])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hook(name: &str, site: usize, original: &[u8]) -> OurWrite {
        OurWrite { name: name.to_string(), kind: WriteKind::Hook, site, original: original.to_vec() }
    }

    /// The game's 32 bytes at a fake entry, and the same bytes with ilhook's 14-byte jump over the first 14.
    fn entry_and_hooked() -> ([u8; 32], [u8; 32]) {
        let game: [u8; 32] = std::array::from_fn(|i| 0x40 + i as u8);
        let mut hooked = game;
        hooked[..14].copy_from_slice(&[0xFF, 0x25, 0, 0, 0, 0, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0, 0]);
        (game, hooked)
    }

    /// Build 24's sign add: hooked first, checked after. With the hook recorded, the check reads the game's bytes.
    #[test]
    fn a_check_over_our_own_hook_reads_the_saved_bytes() {
        let site = 0x1_4060_ba50;
        let (game, hooked) = entry_and_hooked();
        let mut ours = Vec::new();
        for (at, original) in new_ranges(&ours, site, &game, &hooked) {
            ours.push(OurWrite { name: "sign_watch: the NPC sign add".to_string(), kind: WriteKind::Hook, site: at, original });
        }
        assert_eq!(check(&ours, site, &hooked, &game[..20]), Check::Matches);
        // A check that starts inside the jump and runs past it.
        assert_eq!(check(&ours, site + 9, &hooked[9..], &game[9..30]), Check::Matches);
        // Without the record: build 24's verdict.
        assert_eq!(check(&[], site, &hooked, &game[..20]), Check::Differs { at: site, ours: None });
        // A check that expects other bytes inside the hook's range names the hook.
        let mut wrong = game;
        wrong[3] ^= 0xFF;
        assert_eq!(
            check(&ours, site, &hooked, &wrong[..20]),
            Check::Differs { at: site + 3, ours: Some(("sign_watch: the NPC sign add".to_string(), WriteKind::Hook)) }
        );
    }

    /// A one-byte patch (`je` -> `jmp`) and its runtime toggles back and forth: the check reads the game's byte every
    /// time, and a toggle records nothing new.
    #[test]
    fn a_check_over_our_own_patch_reads_the_saved_bytes() {
        let site = 0x1_4067_0000;
        let game = [0x48, 0x85, 0xC0, 0x74, 0x08, 0x90];
        let mut patched = game;
        patched[3] = 0xEB;
        let mut ours = Vec::new();
        let ranges = new_ranges(&ours, site + 3, &game[3..4], &patched[3..4]);
        assert_eq!(ranges, vec![(site + 3, vec![0x74])]);
        ours.extend(ranges.into_iter().map(|(at, original)| OurWrite { name: "p".into(), kind: WriteKind::Patch, site: at, original }));
        assert_eq!(check(&ours, site, &patched, &game), Check::Matches);
        // Written back to the game's byte, then patched again: nothing more to record, the check still matches.
        assert!(new_ranges(&ours, site + 3, &patched[3..4], &game[3..4]).is_empty());
        assert!(new_ranges(&ours, site + 3, &game[3..4], &patched[3..4]).is_empty());
        assert_eq!(check(&ours, site, &game, &game), Check::Matches);
        // A hook placed later over the patched byte keeps the game's byte as its original.
        let mut hooked = patched;
        hooked[..5].copy_from_slice(&[0xE9, 1, 2, 3, 4]);
        let later = new_ranges(&ours, site, &patched, &hooked);
        assert_eq!(later, vec![(site, vec![0x48, 0x85, 0xC0]), (site + 4, vec![0x08])]);
        ours.extend(later.into_iter().map(|(at, original)| hook_at(at, &original)));
        assert_eq!(check(&ours, site, &hooked, &game), Check::Matches);
    }

    /// Review of spec 07: a check whose live bytes match reads no registry (no lock, no overlay: the flag getter's check
    /// runs inside the game's flag-setter hook); a live difference still goes through the overlay.
    #[test]
    fn a_live_match_skips_the_registry() {
        assert_eq!(check_lazy(true, || panic!("the registry was read for a live match")), Check::Matches);
        let site = 0x1_4060_ba50;
        let (game, hooked) = entry_and_hooked();
        let ours = vec![hook("sign_watch: the NPC sign add", site, &game[..14])];
        assert_eq!(check_lazy(false, || check(&ours, site, &hooked, &game[..20])), Check::Matches);
        assert_eq!(check_lazy(false, || check(&[], site, &hooked, &game[..20])), Check::Differs { at: site, ours: None });
    }

    fn hook_at(site: usize, original: &[u8]) -> OurWrite {
        hook("later", site, original)
    }

    /// A patch over one of our hooks' bytes is refused; a patch next to it, or over our own patch (a toggle), is not.
    #[test]
    fn a_patch_never_goes_over_our_own_hook() {
        let site = 0x1_4060_ba50;
        let ours = vec![
            hook("sign_watch: the NPC sign add", site, &[0x48; 14]),
            OurWrite { name: "toggle".to_string(), kind: WriteKind::Patch, site: site + 0x40, original: vec![0x74] },
        ];
        assert_eq!(hook_under(&ours, site, 3).as_deref(), Some("sign_watch: the NPC sign add"));
        assert_eq!(hook_under(&ours, site - 2, 3).as_deref(), Some("sign_watch: the NPC sign add"));
        assert_eq!(hook_under(&ours, site + 13, 1).as_deref(), Some("sign_watch: the NPC sign add"));
        assert_eq!(hook_under(&ours, site + 14, 3), None);
        assert_eq!(hook_under(&ours, site - 3, 3), None);
        assert_eq!(hook_under(&ours, site + 0x40, 1), None);
    }

    /// A real difference outside every recorded range still fails, and names no write of ours.
    #[test]
    fn a_real_difference_outside_our_writes_still_fails() {
        let site = 0x1_406f_8db0;
        let (game, hooked) = entry_and_hooked();
        let ours = vec![hook("x", site, &game[..14])];
        let mut live = hooked;
        live[20] = 0xCC;
        assert_eq!(check(&ours, site, &live, &game), Check::Differs { at: site + 20, ours: None });
        // Short live bytes never match.
        assert_eq!(check(&ours, site + 14, &live[14..18], &game[14..22]), Check::Differs { at: site + 18, ours: None });
        // owner_at and overlay outside a range leave everything alone.
        assert!(owner_at(&ours, site + 14).is_none());
        assert_eq!(owner_at(&ours, site + 13).map(|w| w.name.as_str()), Some("x"));
        let mut far = [1u8; 4];
        overlay(&ours, site + 100, &mut far);
        assert_eq!(far, [1; 4]);
    }

    /// The source rule that keeps the bug class out (spec 07 decision 2): no file but hook.rs names ilhook's
    /// `hook_closure_*` (every hook goes through `hook::place_*`, which records what it wrote), and no file but this one
    /// reads the game's code bytes for a comparison (every byte check goes through `code_matches`, `code_bytes`,
    /// `call_target`, or `live_code` where a check must see a hook's jump). A module's own `code_reads` helper calls
    /// `code_matches`.
    #[test]
    fn no_module_hooks_or_reads_code_bytes_outside_hook_and_patch() {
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
        // The raw byte reads the build 24 checks used (pointer reads of `site`, `addr` or `at` byte by byte, peeks of a
        // call's opcode and displacement, byte-by-byte `all` loops).
        const RAW: [&str; 11] = [
            "((site + i) as *const u8)",
            "((site + k) as *const u8)",
            "((addr + i) as *const u8)",
            "((at + k) as *const u8)",
            "(at as *const u8).read_volatile()",
            "peek::<u8>(site",
            "peek::<u8>(call)",
            "peek::<i32>(site + 1)",
            "peek::<i32>(call + 1)",
            ".all(|i| peek::<u8>(",
            ".all(|k| peek::<u8>(",
        ];
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        walk(&src, &mut files);
        assert!(files.len() > 40);
        let mut failures = Vec::new();
        for path in files {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
            if stem == "patch" {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("source file");
            let lines: Vec<&str> = text.lines().collect();
            for (i, line) in lines.iter().enumerate() {
                let code = line.trim_start();
                if code.starts_with("//") {
                    continue;
                }
                if stem != "hook" && code.contains("hook_closure_") {
                    failures.push(format!("{}:{}: names ilhook's hook_closure_* (use hook::place_*)", path.display(), i + 1));
                }
                if let Some(raw) = RAW.iter().find(|r| code.contains(*r)) {
                    failures.push(format!("{}:{}: reads code bytes itself ({raw}; use patch::code_matches)", path.display(), i + 1));
                }
                if code.contains("fn code_reads(") && !lines[i..(i + 4).min(lines.len())].iter().any(|l| l.contains("crate::patch::code_matches(")) {
                    failures.push(format!("{}:{}: code_reads does not call patch::code_matches", path.display(), i + 1));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
