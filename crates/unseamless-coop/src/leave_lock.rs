//! Fork (2026-12-28): the "going home" button lock exists only while this game is really leaving, and a guest gets the
//! host's reward, not the helper's (docs/plans/2026-12-28/02-the-going-home-lock-and-the-helper-reward.md, PORT item 187;
//! the pure decisions are `unseamless_core::leave_lock`). Build 27 live: after Margit and Godrick the guest's reward popup
//! could not be closed and every grace, door and pickup was dead until a load; the same after each lost session.
//!
//! Static analysis of 2.7.2.0 (read-only): `0x140595E80` (called by the helper's boss clear, the loss handler and the
//! ceremonies' ends) sets the event proxy's +0x75 and bit 0 of its +0x88; `0x140596290` copies +0x75 to
//! ActionButtonMan+0x85 every frame, where `0x140A656D0` refuses every action button. The proxy is
//! `[[0x143D6EED8]+8]`; its constructor `0x1405920F0`, which only a load runs, is the only clear. Found by a search of the
//! whole listing for stores to +0x75 and for the setter's callers.
//!
//! - Every frame in the world: with the lock on, `unseamless_core::leave_lock::release` decides; on a release the byte is
//!   written 0 once. The game's own copy opens ActionButtonMan on its next frame. The setter is not hooked (12 bytes, a
//!   jump needs 14).
//! - After a return home in place and at the end of a join in place (instant_leave.rs, instant_join.rs) the proxy is put
//!   as a load would leave it ([`after_in_place`]).
//! - `0x1405F0400`'s award (RoleParam +0x3C) on a guest gives nothing (flag_sync's award hook asks [`role_reward`]).
//!
//! Live switches `kept_guest_prompts` and `role_reward_veto`.

use std::panic::catch_unwind;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use eldenring::cs::{CSSessionManager, LobbyState};
use unseamless_core::boss_clear::Lobby;
use unseamless_core::leave_lock::{View, home_bits, joined_bits, release, role_reward_vetoed};

use crate::patch::field;

/// The proxy's owner (boss_rules' death event), its proxy at +8.
const LOCK_EVENT_OFFSET: usize = 0x1_43d6_eed8 - 0x1_4000_0000;
const LOCK_EVENT_PROXY: usize = 0x8;
/// The proxy's lock byte and its word.
const PROXY_LOCK: usize = 0x75;
const PROXY_WORD: usize = 0x88;
/// Landmarks (read, never hooked). The setter, whole: mov byte [rcx+75h],1; or dword [rcx+88h],1; ret.
const HOME_LOCK_SET_OFFSET: usize = 0x1_4059_5e80 - 0x1_4000_0000;
const HOME_LOCK_SET_PROLOGUE: [u8; 12] = [0xC6, 0x41, 0x75, 0x01, 0x83, 0x89, 0x88, 0x00, 0x00, 0x00, 0x01, 0xC3];
/// The proxy's frame: movzx ecx,byte [rbx+75h]; mov [rax+85h],cl (rax = ActionButtonMan).
const HOME_LOCK_COPY_OFFSET: usize = 0x1_4059_6390 - 0x1_4000_0000;
const HOME_LOCK_COPY_PROLOGUE: [u8; 10] = [0x0F, 0xB6, 0x4B, 0x75, 0x88, 0x88, 0x85, 0x00, 0x00, 0x00];
/// The constructor: mov dword [rbx+72h],101h (+0x72 and +0x73 on, +0x74 and +0x75 off).
const HOME_LOCK_CTOR_OFFSET: usize = 0x1_4059_217e - 0x1_4000_0000;
const HOME_LOCK_CTOR_PROLOGUE: [u8; 7] = [0xC7, 0x43, 0x72, 0x01, 0x01, 0x00, 0x00];
/// The role reward's call of the item-lot award and the instruction it returns to.
const ROLE_REWARD_CALL_OFFSET: usize = 0x1_405f_0469 - 0x1_4000_0000;
const ROLE_REWARD_CALL_PROLOGUE: [u8; 10] = [0xE8, 0x02, 0xD8, 0xF6, 0xFF, 0x48, 0x8B, 0x5C, 0x24, 0x30];
/// The action buttons' HUD gate `0x14076F390` (log only): `[[0x143D72910]+0x18]+0x92`, bits 0-1 both set = HUD hidden.
const HUD_GATE_OFFSET: usize = 0x1_4076_f390 - 0x1_4000_0000;
const HUD_GATE_PROLOGUE: [u8; 20] =
    [0x40, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8B, 0x59, 0x18, 0xBA, 0x02, 0x00, 0x00, 0x00, 0x48, 0x8D, 0x4C, 0x24, 0x30];
const HUD_MAN_OFFSET: usize = 0x1_43d7_2910 - 0x1_4000_0000;

static BASE: AtomicUsize = AtomicUsize::new(0);
static LOCK_READY: AtomicBool = AtomicBool::new(false);
static REWARD_READY: AtomicBool = AtomicBool::new(false);
static HUD_READY: AtomicBool = AtomicBool::new(false);
const LINES_MAX: u32 = 200;
static LINES: AtomicU32 = AtomicU32::new(0);
const REWARD_LINES_MAX: u32 = 40;
static REWARD_LINES: AtomicU32 = AtomicU32::new(0);

pub fn install(base: usize) {
    let reads = |offset: usize, bytes: &[u8]| crate::door_watch::code_matches(base + offset, bytes);
    let lock = reads(HOME_LOCK_SET_OFFSET, &HOME_LOCK_SET_PROLOGUE)
        && reads(HOME_LOCK_COPY_OFFSET, &HOME_LOCK_COPY_PROLOGUE)
        && reads(HOME_LOCK_CTOR_OFFSET, &HOME_LOCK_CTOR_PROLOGUE);
    let reward = reads(ROLE_REWARD_CALL_OFFSET, &ROLE_REWARD_CALL_PROLOGUE);
    HUD_READY.store(reads(HUD_GATE_OFFSET, &HUD_GATE_PROLOGUE), Ordering::Relaxed);
    BASE.store(base, Ordering::Relaxed);
    LOCK_READY.store(lock, Ordering::Relaxed);
    REWARD_READY.store(reward, Ordering::Relaxed);
    if lock && reward {
        log::info!("leave_lock: the going-home lock and the role reward are where charted");
    } else {
        log::warn!("leave_lock: the code differs (lock {lock}, role reward {reward}); that part is off");
    }
}

/// The current event proxy (None: between worlds, or not ready).
fn proxy() -> Option<usize> {
    let base = BASE.load(Ordering::Relaxed);
    if base == 0 || !LOCK_READY.load(Ordering::Relaxed) {
        return None;
    }
    Some(field::<usize>(field::<usize>(base + LOCK_EVENT_OFFSET, 0), LOCK_EVENT_PROXY)).filter(|p| *p >= 0x10000)
}

fn write_lock_off(proxy: usize) {
    // SAFETY: the live proxy's own byte (the path and the code that uses it checked), on the game thread that sets it.
    unsafe { ((proxy + PROXY_LOCK) as *mut u8).write_volatile(0) };
}

/// (lobby, protocol) of the session manager.
fn session() -> (Lobby, u32) {
    crate::sdk::with_instance::<CSSessionManager, _>(|s| {
        let lobby = match crate::session::read(s).lobby_state {
            LobbyState::Host => Lobby::Host,
            LobbyState::Client => Lobby::Client,
            _ => Lobby::None,
        };
        (lobby, field::<u32>(std::ptr::from_ref(s) as usize, 0x10))
    })
    .unwrap_or((Lobby::None, 0))
}

fn frame() {
    let loading = crate::join_speed::loading() || crate::join_speed::in_load();
    if loading || !crate::world_load::active() || !crate::solo_rules::live_kept_guest_prompts() {
        return;
    }
    let Some(proxy) = proxy() else { return };
    if field::<u8>(proxy, PROXY_LOCK) == 0 {
        return;
    }
    let (lobby, protocol) = session();
    let word = field::<u32>(proxy, PROXY_WORD);
    let view = View {
        lock: true,
        word,
        loading,
        lobby,
        protocol,
        partner: !crate::net_watch::other_members().is_empty(),
        remote_world: crate::flag_sync::this_world_type() != 0,
        ceremony: crate::pseudo_multi::ceremony_on(),
        switching: crate::instant_leave::switching(),
    };
    let Some(why) = release(view) else { return };
    write_lock_off(proxy);
    if crate::door_watch::take_line(&LINES, LINES_MAX, "leave_lock: lines") {
        log::info!("leave_lock: the game's going-home button lock released ({}); proxy +0x88 {word:#x}", why.text());
    }
}

/// Every frame on the game thread.
pub fn tick() {
    let _ = catch_unwind(frame);
}

/// Which change of world in place just ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InPlace {
    Return,
    /// The game's queued trip home, skipped a few seconds after a return: a line only when something was left again.
    ReturnSkip,
    Join,
}

/// No load ran, so the proxy was not made again: its lock and its leaving word are put as a load would leave them (game
/// thread).
pub(crate) fn after_in_place(what: InPlace) {
    let _ = catch_unwind(|| {
        if !crate::solo_rules::live_kept_guest_prompts() {
            return;
        }
        let Some(proxy) = proxy() else { return };
        let (lock, word) = (field::<u8>(proxy, PROXY_LOCK), field::<u32>(proxy, PROXY_WORD));
        let new = if what == InPlace::Join { joined_bits(word) } else { home_bits(word) };
        if lock != 0 {
            write_lock_off(proxy);
        }
        if new != word {
            // SAFETY: as [`write_lock_off`], the same object's word.
            unsafe { ((proxy + PROXY_WORD) as *mut u32).write_volatile(new) };
        }
        if what == InPlace::ReturnSkip && lock == 0 && new == word {
            return;
        }
        if crate::door_watch::take_line(&LINES, LINES_MAX, "leave_lock: lines") {
            let name = if what == InPlace::Join { "join" } else { "return" };
            log::info!("leave_lock: proxy after an in-place {name}: +0x75 {lock} -> 0, +0x88 {word:#x} -> {new:#x}");
        }
    });
}

/// Whether the award of `lot` that returns to `ret` (rva) is the helper's role reward on a guest: then it is not given
/// (flag_sync's award hook, before the original).
pub(crate) fn role_reward(lot: u32, ret: usize, guest: bool) -> bool {
    if !role_reward_vetoed(guest, ret) || !REWARD_READY.load(Ordering::Relaxed) || !crate::solo_rules::live_role_reward_veto() {
        return false;
    }
    if crate::door_watch::take_line(&REWARD_LINES, REWARD_LINES_MAX, "items: role reward lines") {
        log::info!("items: role reward lot {lot} (from {ret:#X}) not given: the helper's reward; the host's reward comes by its copy");
    }
    true
}

/// The lock, the proxy's word and the HUD gate for boss_clear's samples (log only).
pub(crate) fn sample_text() -> String {
    let base = BASE.load(Ordering::Relaxed);
    let hud = if base != 0 && HUD_READY.load(Ordering::Relaxed) {
        let hud = field::<usize>(field::<usize>(base + HUD_MAN_OFFSET, 0), 0x18);
        (hud >= 0x10000).then(|| field::<u8>(hud, 0x92) & 3 == 3)
    } else {
        None
    };
    let hud = hud.map_or("?", |h| if h { "1" } else { "0" });
    match proxy() {
        Some(p) => format!("lock {}, proxy+0x88 {:#x}, HUD hidden {hud}", field::<u8>(p, PROXY_LOCK), field::<u32>(p, PROXY_WORD)),
        None => format!("lock ?, HUD hidden {hud}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The setter's bytes name the two fields this module writes, and the reward call returns to the rva the veto asks.
    #[test]
    fn the_landmarks_name_the_fields() {
        assert_eq!(HOME_LOCK_SET_PROLOGUE[2] as usize, PROXY_LOCK);
        assert_eq!(u32::from_le_bytes(HOME_LOCK_SET_PROLOGUE[6..10].try_into().unwrap()) as usize, PROXY_WORD);
        assert_eq!(HOME_LOCK_COPY_PROLOGUE[3] as usize, PROXY_LOCK);
        assert_eq!(HOME_LOCK_CTOR_PROLOGUE[2] as usize + 3, PROXY_LOCK, "the constructor's dword covers +0x75");
        assert_eq!(HOME_LOCK_CTOR_PROLOGUE[6], 0, "and leaves it 0");
        assert_eq!(ROLE_REWARD_CALL_OFFSET + 5, unseamless_core::leave_lock::ROLE_REWARD_RETURN);
        let rel = i32::from_le_bytes(ROLE_REWARD_CALL_PROLOGUE[1..5].try_into().unwrap()) as isize;
        assert_eq!((ROLE_REWARD_CALL_OFFSET as isize + 5 + rel) as usize, 0x55_DC70);
    }
}
