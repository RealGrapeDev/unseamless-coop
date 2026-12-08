//! Steamworks **flat C API** binding — resolved at runtime against the already-loaded
//! `steam_api64.dll`, never link-time. This is rung 1 of [`docs/COOP-CONNECTION.md`]: read our own
//! SteamID so two players can exchange IDs out of band (Discord) and, later (rung 2), open a private
//! Steam P2P side-channel to each other.
//!
//! ## Why hand-bind, not the `steamworks` crate
//! The crate (a) doesn't link on our `windows-gnu` cdylib target (`steam_api64` is MSVC-oriented —
//! steamworks-rs issue #274) and (b) assumes it *owns* Steam's callback dispatch, which an injected
//! DLL must not do — the game already called `SteamAPI_Init` and runs the dispatch loop; stealing it
//! steals the game's events. So we resolve a handful of flat exports by name (the
//! [`input.rs`](crate::input)/[`saves.rs`](crate::saves) pattern: `GetModuleHandleA` +
//! `GetProcAddress` against a DLL the process already loaded) and **never** touch lifecycle
//! (`SteamAPI_Init`/`Shutdown`/`RunCallbacks`). Rung 1 needs exactly two exports; the data path
//! (rung 2) uses the poll-based `ISteamNetworkingMessages`, which also needs no callback queue.
//!
//! ## Re-deriving the export names after a Steam update
//! The interface **accessor** carries a version suffix (`SteamAPI_SteamUser_v021`) that a Steam client
//! update can bump; the flat method (`SteamAPI_ISteamUser_GetSteamID`) is unversioned. Confirmed
//! against ELDEN RING's bundled DLL on 2026-06-25 (accessor `v021`). We probe a descending version
//! window rather than hardcode, so a bump self-heals; re-confirm the exact names with:
//! ```text
//! x86_64-w64-mingw32-objdump -p "ELDEN RING/Game/steam_api64.dll" | grep SteamAPI_SteamUser_v
//! ```
//!
//! Threading: [`start`] runs on its own short-lived thread (Steam comes up *after* our early
//! `dinput8` load, so it polls until ready); [`self_steam_id`] is read non-blocking from the overlay's
//! Present thread. The only shared state is one [`AtomicU64`].

use std::ffi::{CString, c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use unseamless_core::build_check::{self, Partner};
use unseamless_core::diagnostics::{LobbyRole, peer_tag};
use unseamless_core::protocol::PROTOCOL_VERSION;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
use windows::core::{PCSTR, s};

/// Our own 64-bit SteamID once resolved; `0` until then. `0` is not a valid individual SteamID (its
/// universe/type nibbles are non-zero — see [`is_plausible_steam_id`]), so it doubles as "unknown".
static SELF_STEAM_ID: AtomicU64 = AtomicU64::new(0);

/// Descending probe window for the versioned `SteamAPI_SteamUser_vNNN` accessor. The current export is
/// `v021`; the window brackets it generously so a future Steam SDK bump resolves without a code change.
/// First (highest) version that resolves wins — Valve normally exports a single accessor version, and
/// the newest is the right one if several are present.
const IFACE_VERSION_MIN: u32 = 10;
const IFACE_VERSION_MAX: u32 = 40;

/// Poll budget for [`start`]: Steam is initialized by the game (`SteamAPI_Init`) early in startup, but
/// we load as `dinput8.dll` *earlier*, so the accessor can return null for a moment. Success is
/// typically the first or second attempt, but a slow start can take much longer: fork, 2026-11-30, a
/// game in a Sandboxie box (the second Steam account of a local two-player test) initialized Steam
/// ~40 s after start, 6 s after the old 30 s budget had given up for good. 600 × 500 ms = 5 min.
const QUERY_MAX_ATTEMPTS: u32 = 600;
const QUERY_RETRY_DELAY: Duration = Duration::from_millis(500);

/// `ISteamUser* SteamAPI_SteamUser_vNNN(void)` — the interface accessor. Returns null before
/// `SteamAPI_Init`. On x64 Windows there is a single calling convention, so `extern "C"` matches the
/// flat API's declared linkage exactly.
type SteamUserAccessor = unsafe extern "C" fn() -> *mut c_void;
/// `uint64 SteamAPI_ISteamUser_GetSteamID(ISteamUser* self)` — the flat wrapper returns the CSteamID as
/// a plain `uint64` (in RAX; no by-value struct ABI to worry about).
type GetSteamIdFn = unsafe extern "C" fn(*mut c_void) -> u64;

/// Our own SteamID, or `None` until Steam has been queried successfully. Non-blocking single atomic
/// load — safe to call every frame from the overlay's Present thread.
pub fn self_steam_id() -> Option<u64> {
    match SELF_STEAM_ID.load(Ordering::Relaxed) {
        0 => None,
        id => Some(id),
    }
}

/// How long the dependent waiters (the co-op driver, the readiness probe) should poll for rung 1 to
/// resolve our own SteamID before giving up. Sized just past rung 1's own resolver budget
/// (`QUERY_MAX_ATTEMPTS * QUERY_RETRY_DELAY` = 5 min, after which [`SELF_STEAM_ID`] can never become
/// non-zero): once that poller gives up there's nothing left to wait for, so polling much longer would
/// only spin uselessly. Single-sourced here so every waiter agrees on the budget + cadence.
pub const SELF_ID_TIMEOUT: Duration = Duration::from_secs(305);
/// Poll cadence while waiting for the SteamID — see [`SELF_ID_TIMEOUT`].
pub const SELF_ID_POLL: Duration = Duration::from_millis(250);

/// Block until rung 1 publishes our own SteamID, or `timeout` elapses (then `None`). Polls
/// [`self_steam_id`] every [`SELF_ID_POLL`]. The canonical wait loop shared by the readiness probe
/// ([`crate::steam_ready`]) and the co-op driver ([`crate::coop`]) — the latter wraps it with its own
/// stale-session early-out, so the loop/constants live here once.
pub fn wait_for_self_id(timeout: Duration) -> Option<u64> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(id) = self_steam_id() {
            return Some(id);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(SELF_ID_POLL);
    }
}

/// Spawn the one-shot resolver thread. Polls the flat API until Steam is up, then publishes our
/// SteamID into [`SELF_STEAM_ID`] and logs it. Independent of the overlay kill-switch so the ID is
/// logged even when the overlay is off. Detached and short-lived (like the init/overlay threads).
pub fn start() {
    std::thread::spawn(|| {
        for attempt in 1..=QUERY_MAX_ATTEMPTS {
            match query_self() {
                Ok((id, version)) => {
                    SELF_STEAM_ID.store(id, Ordering::Relaxed);
                    // The tag, never the id: this log leaves the PC (privacy.rs).
                    log::info!("steam: own SteamID {} (via SteamAPI_SteamUser_v{version:03})", peer_tag(id));
                    return;
                }
                // Expected early (Steam not initialized yet) — keep it at debug so it doesn't spam the
                // milestone log, then surface a single warning if it never comes up.
                // The first ten, then one every 10 s, so a long wait doesn't flood the log.
                Err(e) if attempt <= 10 || attempt % 20 == 0 => {
                    log::debug!("steam: SteamID not ready (attempt {attempt}/{QUERY_MAX_ATTEMPTS}): {e}")
                }
                Err(_) => {}
            }
            std::thread::sleep(QUERY_RETRY_DELAY);
        }
        log::warn!(
            "steam: couldn't read own SteamID after {QUERY_MAX_ATTEMPTS} attempts; the identity panel stays blank"
        );
    });
}

/// Resolve the two exports and read our SteamID. Returns the ID and the accessor version that resolved
/// (for the log line). `Err` on any missing export, a null interface (Steam not up yet), or an
/// implausible ID — all of which [`start`] treats as "retry".
fn query_self() -> Result<(u64, u32), String> {
    // We never loaded steam_api64 ourselves — the game did (it's dynamically linked at load time via
    // the game's import table). `GetModuleHandleA` just borrows that already-mapped handle, never
    // triggering a DLL search; not-found means Steam hasn't loaded yet (retry).
    let module = unsafe { GetModuleHandleA(s!("steam_api64.dll")) }
        .map_err(|e| format!("steam_api64.dll not loaded: {e}"))?;

    let (accessor, version) = resolve_user_accessor(module)
        .ok_or_else(|| format!("no SteamAPI_SteamUser_v{IFACE_VERSION_MIN:03}..={IFACE_VERSION_MAX:03} accessor export"))?;
    let addr = unsafe { GetProcAddress(module, s!("SteamAPI_ISteamUser_GetSteamID")) }
        .ok_or_else(|| "SteamAPI_ISteamUser_GetSteamID export not found".to_string())? as usize;
    // SAFETY: the export's signature is the documented flat-API one; transmuting the resolved address
    // to it is the standard GetProcAddress binding (same as input.rs/saves.rs).
    let get_steam_id: GetSteamIdFn = unsafe { std::mem::transmute(addr) };

    // SAFETY: `accessor`/`get_steam_id` are resolved Steam exports; the accessor takes no args, and
    // GetSteamID takes the interface pointer it returns. We call no lifecycle/dispatch functions.
    let mut user = unsafe { accessor() };
    if user.is_null() {
        // Fork, 2026-11-30: the flat accessor caches its interface in a SteamAPI context. A game whose
        // `SteamAPI_Init` runs late (~40 s, a game in a Sandboxie box) while this thread polls can be
        // left with a cached null for good: the second account's game sat in the world with Steam up
        // and the accessor still null after 4 min. So ask Steam directly (uncached) for the user's
        // interface: `SteamInternal_FindOrCreateUserInterface(SteamAPI_GetHSteamUser(), "SteamUser0NN")`.
        let h_user = steam_user_handle(module);
        if h_user == 0 {
            return Err("ISteamUser accessor returned null and no Steam user handle yet (Steam not initialized yet)".to_string());
        }
        user = find_user_interface(module, h_user, version);
        if user.is_null() {
            return Err(format!(
                "ISteamUser accessor returned null; the direct lookup with user handle {h_user} returned null too"
            ));
        }
        log_direct_once(h_user);
    }
    let id = unsafe { get_steam_id(user) };
    if !is_plausible_steam_id(id) {
        // Not the value: what is wrong with it is in its upper half; the lower half would be an account number.
        return Err(format!(
            "implausible SteamID (upper half {:#010x}, lower half {}) (not a logged-in individual account?)",
            id >> 32,
            if id & 0xffff_ffff == 0 { "zero" } else { "nonzero" }
        ));
    }
    Ok((id, version))
}

/// `SteamAPI_GetHSteamUser()`: the logged-in user's handle once `SteamAPI_Init` has run, else 0 (also 0
/// when the export is missing).
fn steam_user_handle(module: HMODULE) -> i32 {
    type GetHSteamUserFn = unsafe extern "C" fn() -> i32;
    let Some(proc) = (unsafe { GetProcAddress(module, s!("SteamAPI_GetHSteamUser")) }) else {
        return 0;
    };
    // SAFETY: the documented flat-API export, no arguments.
    let f: GetHSteamUserFn = unsafe { std::mem::transmute(proc as usize) };
    unsafe { f() }
}

/// `SteamInternal_FindOrCreateUserInterface(h_user, "SteamUser0NN")` for accessor version `version`:
/// the uncached interface lookup the flat accessor wraps. Null when it fails or the export is missing.
fn find_user_interface(module: HMODULE, h_user: i32, version: u32) -> *mut c_void {
    type FindFn = unsafe extern "C" fn(i32, *const u8) -> *mut c_void;
    let Some(proc) = (unsafe { GetProcAddress(module, s!("SteamInternal_FindOrCreateUserInterface")) }) else {
        return std::ptr::null_mut();
    };
    let Ok(name) = CString::new(format!("SteamUser{version:03}")) else {
        return std::ptr::null_mut();
    };
    // SAFETY: the steam_api export's documented signature (HSteamUser, const char* version); `name`
    // outlives the call.
    let f: FindFn = unsafe { std::mem::transmute(proc as usize) };
    unsafe { f(h_user, name.as_ptr().cast()) }
}

/// Say once that the SteamID came from the direct lookup (the cached accessor was stuck at null).
fn log_direct_once(h_user: i32) {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Ordering::Relaxed) {
        log::info!("steam: the cached ISteamUser accessor returned null with Steam up (user handle {h_user}); using the direct interface lookup");
    }
}

/// Probe `SteamAPI_SteamUser_vNNN` from the highest candidate version down, returning the first that
/// resolves. The `CString` per probe is cheap relative to the (rare, one-shot) resolve.
fn resolve_user_accessor(module: HMODULE) -> Option<(SteamUserAccessor, u32)> {
    for version in (IFACE_VERSION_MIN..=IFACE_VERSION_MAX).rev() {
        let name = CString::new(format!("SteamAPI_SteamUser_v{version:03}")).ok()?;
        // GetProcAddress wants a NUL-terminated `PCSTR`; `CString` provides exactly that. It must stay
        // alive across the call — it does, owned by `name` for this iteration.
        if let Some(proc) = unsafe { GetProcAddress(module, PCSTR(name.as_ptr() as *const u8)) } {
            // SAFETY: resolved export; the accessor's ABI is the flat-API one declared on the type.
            let accessor: SteamUserAccessor = unsafe { std::mem::transmute(proc as usize) };
            return Some((accessor, version));
        }
    }
    None
}

/// Sanity-gate a value returned by `GetSteamID`. A real **individual** SteamID64 packs a non-zero
/// universe (bits 56..63) and account type (bits 52..55) above the 32-bit account id, so the high
/// dword is always non-zero — which rules out `0` (our "unknown" sentinel) and small garbage that a
/// not-yet-logged-in Steam could otherwise hand back. Deliberately lenient (not a strict type check)
/// so an unusual-but-real account isn't rejected.
fn is_plausible_steam_id(id: u64) -> bool {
    (id >> 32) != 0
}

// The type-5 producer (docs/STATE.md > Next): `get_auth_session_ticket` is the ticket source the hand-frame
// sender (`session_probe::TransportStandupDriver`, `[debug.probes] send_type5`) frames into a type-5 message.

/// `HAuthTicket SteamAPI_ISteamUser_GetAuthSessionTicket(ISteamUser*, void* pTicket, int cbMaxTicket,
/// uint32* pcbTicket)` — the flat wrapper for the **v021** (ELDEN RING) shape. NB: v022+ (SDK 1.57) added a
/// trailing `const SteamNetworkingIdentity*` arg; ELDEN RING bundles v021, so this 4-arg form matches. The
/// extra arg on a newer client would be read as garbage — re-confirm the accessor version if Steam bumps
/// (`objdump -p steam_api64.dll | grep SteamAPI_SteamUser_v`).
type GetAuthTicketFn = unsafe extern "C" fn(*mut c_void, *mut u8, i32, *mut u32) -> u32;

/// Max Steam session-auth-ticket length. Classic tickets are ~234B; the SDK cap is ~1024B, which also fits
/// the DLNW3D type-5 length field (charted `1..0x400`), so a ticket is always a legal type-5 blob.
const AUTH_TICKET_MAX: usize = 1024;

/// Fetch a Steam **session auth ticket** for peer-to-peer auth — the joiner's DLNW3D **type-5** payload that
/// the host validates via `BeginAuthSession` (`0x142406e90`) to set `member+0x152=1` and complete the
/// handshake (see docs/STATE.md > Next (b)). Returns the raw ticket bytes (a legal type-5 blob), or `None`
/// if Steam / the export isn't resolvable yet.
///
/// ⚠️ Caveat the producer must respect: `GetAuthSessionTicket` populates the bytes **synchronously**, but the
/// ticket is only *accepted* by a remote `BeginAuthSession` after Steam fires `GetAuthSessionTicketResponse_t`
/// (~ms, k_EResultOK). ELDEN RING owns the Steam callback pump, so we can't wait on that callback directly —
/// the producer should fetch once early and retry the type-5 send on a throttle (the first sends may be
/// rejected until the ticket goes valid). This is the one real unknown in option (b); the type5-chart lane is
/// charting whether the host validator actually enforces `BeginAuthSession` success or is looser.
pub fn get_auth_session_ticket() -> Option<Vec<u8>> {
    let module = unsafe { GetModuleHandleA(s!("steam_api64.dll")) }.ok()?;
    let (accessor, _version) = resolve_user_accessor(module)?;
    let addr = unsafe { GetProcAddress(module, s!("SteamAPI_ISteamUser_GetAuthSessionTicket")) }? as usize;
    // SAFETY: resolved flat export; the 4-arg v021 signature is transmuted here (same binding discipline as
    // `query_self`). The accessor takes no args; the ticket call writes only into our stack buffer + `written`.
    let get_ticket: GetAuthTicketFn = unsafe { std::mem::transmute(addr) };
    let user = unsafe { accessor() };
    if user.is_null() {
        return None; // Steam not initialized yet
    }
    let mut buf = [0u8; AUTH_TICKET_MAX];
    let mut written: u32 = 0;
    let _handle = unsafe { get_ticket(user, buf.as_mut_ptr(), buf.len() as i32, &mut written) };
    let n = (written as usize).min(buf.len());
    if n == 0 {
        return None;
    }
    Some(buf[..n].to_vec())
}

/// The resolved `SteamAPI_SteamUser_vNNN` accessor and `SteamAPI_ISteamUser_BLoggedOn`, kept once both
/// resolved (0 = not yet), so a caller that asks every frame makes no `GetProcAddress` call after the first.
static LOGGED_ON_ACCESSOR: AtomicUsize = AtomicUsize::new(0);
static LOGGED_ON_FN: AtomicUsize = AtomicUsize::new(0);

/// Is this game's Steam user signed in to Steam's servers (`ISteamUser::BLoggedOn`)? `None` while Steam is
/// not up (the module, an export or the user interface missing). Fork, 2026-12-07 (spec 05, the host's
/// container repair waits for it): the installed DLL's `SteamAPI_ISteamUser_BLoggedOn` stub is shared with
/// `SteamAPI_ISteamNetworkingMessages_ReceiveMessagesOnChannel` (folded identical thunks: load the vtable,
/// jump through slot +0x08), so it is only ever called with the ISteamUser pointer the accessor returns.
pub(crate) fn logged_on() -> Option<bool> {
    type BLoggedOnFn = unsafe extern "C" fn(*mut c_void) -> bool;
    let mut accessor = LOGGED_ON_ACCESSOR.load(Ordering::Relaxed);
    let mut logged = LOGGED_ON_FN.load(Ordering::Relaxed);
    if accessor == 0 || logged == 0 {
        let module = unsafe { GetModuleHandleA(s!("steam_api64.dll")) }.ok()?;
        let (acc, _version) = resolve_user_accessor(module)?;
        logged = proc_addr(module, s!("SteamAPI_ISteamUser_BLoggedOn"))?;
        accessor = acc as usize;
        LOGGED_ON_ACCESSOR.store(accessor, Ordering::Relaxed);
        LOGGED_ON_FN.store(logged, Ordering::Relaxed);
    }
    // SAFETY: both are resolved flat exports, transmuted to their documented signatures (as
    // `query_self` does); the accessor takes no args and a null interface means Steam is not up.
    let accessor: SteamUserAccessor = unsafe { std::mem::transmute::<usize, SteamUserAccessor>(accessor) };
    let user = unsafe { accessor() };
    if user.is_null() {
        return None;
    }
    let blogged_on: BLoggedOnFn = unsafe { std::mem::transmute::<usize, BLoggedOnFn>(logged) };
    Some(unsafe { blogged_on(user) })
}

// ===================================================================================================
// Rung 2: ISteamNetworkingMessages — the poll-based Steam P2P side-channel.
//
// The data path for the private side-channel ([`crate::coop`]). Same hand-bind discipline as rung 1
// above: resolve the flat exports by name against the already-loaded `steam_api64.dll`, never touch
// Steam's lifecycle/callback dispatch (the game owns it). `ISteamNetworkingMessages` is chosen
// precisely because its receive side is a **poll** (`ReceiveMessagesOnChannel`), so we never run the
// callback queue — sending to a user auto-opens the session, and because we know the peer out of band
// we also `AcceptSessionWithUser` proactively instead of waiting on the SessionRequest callback.
//
// Re-deriving the exports after a Steam update (per AGENTS.md > "Document how to re-derive RE
// results"): the four flat methods are unversioned; only the interface accessor carries a version
// (`…_v002`, confirmed in ELDEN RING's bundled DLL on 2026-06-25). Re-confirm with:
//   x86_64-w64-mingw32-objdump -p "ELDEN RING/Game/steam_api64.dll" | grep SteamNetworkingMessages
// The struct layouts (`SteamNetworkingIdentity`, `SteamNetworkingMessage_t`) are public POD from the
// Steamworks SDK header `steamnetworkingtypes.h` — stable ABI, charted by offset below.

/// Our private side-channel's channel on `ISteamNetworkingMessages`. Distinctive and non-zero so it
/// can't collide with any channel the game itself might use (Elden Ring's netcode predates this API,
/// so a clash is unlikely regardless). Both peers agree because it's a constant in the one mod they
/// both run. (`"UC"` in ASCII.)
const SIDE_CHANNEL: i32 = 0x5543;
/// `k_nSteamNetworkingSend_Reliable` (steamnetworkingtypes.h). Our control frames are small and must
/// arrive (handshake, config sync); the reliable lane retransmits and auto-opens the session. The
/// host-tested `Peer` still tolerates loss/dup/reorder, so this is belt-and-suspenders, not a crutch.
const SEND_RELIABLE: i32 = 8;
/// `k_nSteamNetworkingSend_AutoRestartBrokenSession` (steamnetworkingtypes.h): a send on a session that failed or was
/// closed starts a new one instead of being refused. Cross review of the merged batch (live switch `send_auto_restart`,
/// planned fix C4 of docs/plans/2026-12-07b/01 moved into this batch): test 8 (host runs 1 and 2) left a session to a
/// player who had quit in state 5 (ProblemDetectedLocally), opened by sends after the goodbye and never closed; every
/// send of the next link then came back refused (EResult 35) for the whole handshake ("Couldn't reach your friend" on
/// both games). The header's own cure is this flag or CloseSessionWithUser.
const SEND_AUTO_RESTART: i32 = 32;
/// `k_EResultOK` — `SendMessageToUser`'s success return.
pub(crate) const RESULT_OK: i32 = 1;
/// `k_ESteamNetworkingIdentityType_SteamID` — the identity-union discriminant we set/expect.
const IDENTITY_TYPE_STEAM_ID: i32 = 16;
/// How many messages to pull per `ReceiveMessagesOnChannel` call, and a hard cap on calls per poll
/// (`RECV_BATCH * RECV_MAX_CALLS` frames) so a flood can't pin the driver thread — the rest waits for
/// the next ~10 Hz poll. Far above our control-message rate.
const RECV_BATCH: usize = 32;
const RECV_MAX_CALLS: usize = 64;
/// Sanity ceiling on a single received frame before we allocate to copy it out. Our control frames
/// are tiny (the largest, a forwarded log, is `protocol::MAX_LOG_MSG` + a small header ≈ 2 KB); 8 KB
/// is generous headroom. A frame past this is dropped (the message is still released, just not
/// copied), so a buggy/hostile partner can't force a huge per-frame allocation ahead of the core
/// decoder's own validation.
const MAX_FRAME: i32 = 8 * 1024;

/// Descending probe window for the versioned accessor
/// `SteamAPI_SteamNetworkingMessages_SteamAPI_vNNN` (note the doubled `SteamAPI` — that *is* the
/// exported name). `v002` confirmed; the window self-heals a future bump, like the rung-1 accessor.
const NET_IFACE_VERSION_MIN: u32 = 1;
const NET_IFACE_VERSION_MAX: u32 = 10;

/// `SteamNetworkingIdentity` — the public POD from `steamnetworkingtypes.h`: a 136-byte tagged union
/// (`m_eType` @0, `m_cbSize` @4, then a 128-byte union @8), 8-aligned because the union holds a
/// `uint64`. We only ever populate/read the SteamID variant, so we build/parse it from the documented
/// layout directly rather than depend on the `SteamAPI_SteamNetworkingIdentity_*` helper exports
/// (fewer resolves that could be absent; the layout is stable ABI).
#[repr(C, align(8))]
#[derive(Clone, Copy)]
struct SteamNetworkingIdentity {
    /// `m_eType` — [`IDENTITY_TYPE_STEAM_ID`] for the only variant we use.
    e_type: i32,
    /// `m_cbSize` — bytes of the active union member (`8` for a SteamID64).
    cb_size: i32,
    /// The 128-byte union; for a SteamID the first 8 bytes are the id, little-endian.
    union_data: [u8; 128],
}

impl SteamNetworkingIdentity {
    fn for_steam_id(id: u64) -> Self {
        let mut union_data = [0u8; 128];
        union_data[..8].copy_from_slice(&id.to_le_bytes());
        Self { e_type: IDENTITY_TYPE_STEAM_ID, cb_size: 8, union_data }
    }

    /// The SteamID64 if this identity is the SteamID variant, else `None` (a foreign identity type we
    /// don't speak — the message is dropped rather than misattributed to a phantom peer).
    fn steam_id(&self) -> Option<u64> {
        (self.e_type == IDENTITY_TYPE_STEAM_ID)
            .then(|| u64::from_le_bytes(self.union_data[..8].try_into().expect("8 of 128 bytes")))
    }
}

/// `SteamNetworkingMessage_t` — the received-message struct (`steamnetworkingtypes.h`). Steam
/// allocates and owns it; we read `m_pData`/`m_cbSize`/`m_identityPeer`, copy the payload out, then
/// hand it back via `m_pfnRelease` (the canonical free — the SDK's inline `Release()` just calls this
/// pointer). Charted in full so the release pointer at offset 184 lands correctly.
#[repr(C)]
struct SteamNetworkingMessage {
    data: *mut c_void,                      // m_pData        @0
    size: i32,                              // m_cbSize       @8
    conn: u32,                              // m_conn         @12
    identity_peer: SteamNetworkingIdentity, // m_identityPeer @16 (136)
    conn_user_data: i64,                    // m_nConnUserData       @152
    usec_time_received: i64,                // m_usecTimeReceived    @160
    message_number: i64,                    // m_nMessageNumber      @168
    pfn_free_data: Option<unsafe extern "C" fn(*mut SteamNetworkingMessage)>, // @176
    pfn_release: Option<unsafe extern "C" fn(*mut SteamNetworkingMessage)>,   // @184
    channel: i32,                           // m_nChannel     @192
    flags: i32,                             // m_nFlags       @196
    user_data: i64,                         // m_nUserData    @200
    idx_lane: u16,                          // m_idxLane      @208
    _pad: u16,                              // @210
}

// A wrong field offset here is silent UB at runtime (we deref Steam-owned memory by these offsets),
// so pin the load-bearing ones against the public `steamnetworkingtypes.h` layout at compile time —
// `offset_of!`/`size_of` are const, so this fails the build (even cross-compiling) if the structs
// ever skew from the documented ABI.
const _: () = {
    assert!(size_of::<SteamNetworkingIdentity>() == 136);
    assert!(size_of::<SteamNetworkingMessage>() == 216);
    assert!(std::mem::offset_of!(SteamNetworkingMessage, data) == 0);
    assert!(std::mem::offset_of!(SteamNetworkingMessage, size) == 8);
    assert!(std::mem::offset_of!(SteamNetworkingMessage, identity_peer) == 16);
    assert!(std::mem::offset_of!(SteamNetworkingMessage, pfn_release) == 184);
};

/// `ISteamNetworkingMessages* SteamAPI_SteamNetworkingMessages_SteamAPI_vNNN(void)`.
type NetMessagesAccessor = unsafe extern "C" fn() -> *mut c_void;
/// `EResult SendMessageToUser(self, const SteamNetworkingIdentity&, const void* data, uint32 len,
/// int sendFlags, int channel)` — the identity is by const-ref, i.e. a pointer in the ABI.
type SendMessageToUserFn = unsafe extern "C" fn(
    *mut c_void,
    *const SteamNetworkingIdentity,
    *const c_void,
    u32,
    i32,
    i32,
) -> i32;
/// `int ReceiveMessagesOnChannel(self, int channel, SteamNetworkingMessage_t** out, int maxMessages)`.
type ReceiveMessagesFn =
    unsafe extern "C" fn(*mut c_void, i32, *mut *mut SteamNetworkingMessage, i32) -> i32;
/// `bool AcceptSessionWithUser(self, const SteamNetworkingIdentity&)`.
type AcceptSessionFn = unsafe extern "C" fn(*mut c_void, *const SteamNetworkingIdentity) -> bool;
/// `bool CloseSessionWithUser(self, const SteamNetworkingIdentity&)` (docs/plans/2026-12-07b/06-rejoin-in-place-link.md,
/// PORT item 125, live switch `link_lifecycle`). The installed `steam_api64.dll`'s flat export is a two-instruction stub
/// through slot +0x18 of its first argument; the linker folded it with every other +0x18 stub (ISteamNetworking's
/// AcceptP2PSessionWithUser among them), so it is only ever called with the `ISteamNetworkingMessages` pointer.
type CloseSessionFn = unsafe extern "C" fn(*mut c_void, *const SteamNetworkingIdentity) -> bool;

/// `SteamNetConnectionRealTimeStatus_t` (`steamnetworkingtypes.h`, 120 bytes): the live status of a
/// connection. Fork (2026-12-02): read for the connection logs.
#[repr(C)]
#[derive(Default)]
struct RealTimeStatus {
    state: i32,
    ping: i32,
    quality_local: f32,
    quality_remote: f32,
    out_packets_per_sec: f32,
    out_bytes_per_sec: f32,
    in_packets_per_sec: f32,
    in_bytes_per_sec: f32,
    send_rate: i32,
    pending_unreliable: i32,
    pending_reliable: i32,
    sent_unacked_reliable: i32,
    queue_time_us: i64,
    reserved: [u32; 16],
}
const _: () = assert!(size_of::<RealTimeStatus>() == 120);

/// `SteamNetConnectionInfo_t` (`steamnetworkingtypes.h`, 696 bytes, 8-byte packing on Windows): who a connection is
/// with, its state and, once it ended or failed, why. Fork (2026-12-07, docs/plans/2026-12-07b/01-rejoin-without-
/// restart.md, PORT item 120, live switch `rejoin_watch`): read for the rejoin probe's lines (`m_eState`,
/// `m_eEndReason`, `m_szEndDebug`). The game's `steam_api64.dll` exports `SteamNetworkingSockets009` and
/// `SteamNetworkingUtils003` (SDK 1.5x); this struct's layout is the same in every SDK since 1.46 (the newer
/// `m_nFlags` took one of the reserved dwords).
#[repr(C, align(8))]
struct ConnInfo {
    identity_remote: SteamNetworkingIdentity, // m_identityRemote @0 (136)
    user_data: i64,                           // m_nUserData      @136
    listen_socket: u32,                       // m_hListenSocket  @144
    addr_remote: [u8; 18],                    // m_addrRemote     @148 (16-byte address + port, packed)
    pad1: u16,                                // m__pad1          @166
    pop_remote: u32,                          // m_idPOPRemote    @168
    pop_relay: u32,                           // m_idPOPRelay     @172
    state: i32,                               // m_eState         @176
    end_reason: i32,                          // m_eEndReason     @180
    end_debug: [u8; 128],                     // m_szEndDebug     @184
    description: [u8; 128],                   // m_szConnectionDescription @312
    flags: i32,                               // m_nFlags         @440
    reserved: [u32; 63],                      // reserved         @444
}

impl ConnInfo {
    fn zeroed() -> Self {
        ConnInfo {
            identity_remote: SteamNetworkingIdentity { e_type: 0, cb_size: 0, union_data: [0; 128] },
            user_data: 0,
            listen_socket: 0,
            addr_remote: [0; 18],
            pad1: 0,
            pop_remote: 0,
            pop_relay: 0,
            state: 0,
            end_reason: 0,
            end_debug: [0; 128],
            description: [0; 128],
            flags: 0,
            reserved: [0; 63],
        }
    }
}

const _: () = {
    assert!(size_of::<ConnInfo>() == 696);
    assert!(std::mem::offset_of!(ConnInfo, state) == 176);
    assert!(std::mem::offset_of!(ConnInfo, end_reason) == 180);
    assert!(std::mem::offset_of!(ConnInfo, end_debug) == 184);
    assert!(std::mem::offset_of!(ConnInfo, description) == 312);
    assert!(std::mem::offset_of!(ConnInfo, flags) == 440);
};

/// Steam's end text of a connection (`m_szEndDebug`): up to the first NUL, at most 127 bytes, scrubbed like any text a
/// statement prints (it can name the other player).
fn end_debug_text(raw: &[u8]) -> String {
    let len = raw.iter().position(|b| *b == 0).unwrap_or(raw.len()).min(127);
    crate::privacy::text(&String::from_utf8_lossy(&raw[..len]))
}

/// `ESteamNetworkingConnectionState GetSessionConnectionInfo(self, const SteamNetworkingIdentity&,
/// SteamNetConnectionInfo_t* (optional), SteamNetConnectionRealTimeStatus_t* (optional))`.
type GetSessionInfoFn = unsafe extern "C" fn(*mut c_void, *const SteamNetworkingIdentity, *mut c_void, *mut RealTimeStatus) -> i32;

/// Fork (2026-12-02): read-only status of our side channel's Steam session with a peer (ping, quality,
/// queues) for the connection logs. Owned by the co-op driver thread like [`Networking`].
#[derive(Clone, Copy)]
pub struct LinkStatus {
    iface: *mut c_void,
    get: GetSessionInfoFn,
}

impl LinkStatus {
    pub fn resolve() -> Option<LinkStatus> {
        // SAFETY: plain lookups in the already-loaded steam_api64.dll (same as `Networking::resolve`).
        let module = unsafe { GetModuleHandleA(s!("steam_api64.dll")) }.ok()?;
        let (accessor, _) = resolve_net_accessor(module)?;
        // SAFETY: the resolved no-argument interface accessor.
        let iface = unsafe { accessor() };
        if iface.is_null() {
            return None;
        }
        // SAFETY: the resolved flat method has this signature (Steamworks SDK).
        let get: GetSessionInfoFn = unsafe {
            std::mem::transmute(resolve_method(
                module,
                "GetSessionConnectionInfo",
                s!("SteamAPI_ISteamNetworkingMessages_GetSessionConnectionInfo"),
            )?)
        };
        Some(LinkStatus { iface, get })
    }

    /// One line: state, ping, quality both ends, rates, queues.
    pub fn describe(&self, peer: u64) -> String {
        let identity = SteamNetworkingIdentity::for_steam_id(peer);
        let mut st = RealTimeStatus::default();
        // SAFETY: the resolved flat method; `identity` is a valid SteamID identity; info is optional
        // (null); `st` is ours, written by Steam.
        let state = unsafe { (self.get)(self.iface, &identity, std::ptr::null_mut(), &mut st) };
        format!("state {state} {}", status_text(&st))
    }

    /// [`describe`](Self::describe) with the connection info read too (rejoin probe, live switch `rejoin_watch`): the
    /// state, Steam's end reason and end text, then `describe`'s fields. Read only: the same query.
    pub fn describe_full(&self, peer: u64) -> String {
        let (state, info, st) = self.query_full(peer);
        format!(
            "state {state} end reason {} end debug \"{}\" | {}",
            info.end_reason,
            end_debug_text(&info.end_debug),
            status_text(&st)
        )
    }

    /// The state, the connection info and the live status in one query (read only).
    fn query_full(&self, peer: u64) -> (i32, ConnInfo, RealTimeStatus) {
        let identity = SteamNetworkingIdentity::for_steam_id(peer);
        let mut st = RealTimeStatus::default();
        let mut info = ConnInfo::zeroed();
        // SAFETY: the resolved flat method; `identity` is a valid SteamID identity; `info` (696 bytes, the SDK's
        // `SteamNetConnectionInfo_t`, size and offsets asserted above) and `st` are ours, written by Steam.
        let state = unsafe { (self.get)(self.iface, &identity, &mut info as *mut ConnInfo as *mut c_void, &mut st) };
        (state, info, st)
    }

    /// The session's send queue (docs/plans/2026-12-07b/06-rejoin-in-place-link.md, live switch `link_lifecycle`): its
    /// state, the reliable bytes not sent yet and the reliable bytes sent but not acknowledged. Both counts at 0 = every
    /// reliable message sent was acknowledged (our goodbye is flushed before a close).
    pub fn queue(&self, peer: u64) -> (i32, i32, i32) {
        let identity = SteamNetworkingIdentity::for_steam_id(peer);
        let mut st = RealTimeStatus::default();
        // SAFETY: as `describe`: the resolved flat method, a valid identity, info null, `st` ours.
        let state = unsafe { (self.get)(self.iface, &identity, std::ptr::null_mut(), &mut st) };
        (state, st.pending_reliable, st.sent_unacked_reliable)
    }

    /// The session's state, Steam's end reason and end text (the query of [`describe_full`](Self::describe_full)); read
    /// before a close, which erases them.
    pub fn end_of(&self, peer: u64) -> (i32, i32, String) {
        let (state, info, _) = self.query_full(peer);
        (state, info.end_reason, end_debug_text(&info.end_debug))
    }
}

/// `describe`'s fields after the state: ping, quality both ends, rates, queues.
fn status_text(st: &RealTimeStatus) -> String {
    format!(
        "ping {} ms quality here {:.2} there {:.2} | out {:.1} pk/s {:.0} B/s in {:.1} pk/s {:.0} B/s | pending {} B reliable {} B unreliable, queue {} us",
        st.ping,
        st.quality_local,
        st.quality_remote,
        st.out_packets_per_sec,
        st.out_bytes_per_sec,
        st.in_packets_per_sec,
        st.in_bytes_per_sec,
        st.pending_reliable,
        st.pending_unreliable,
        st.queue_time_us
    )
}

/// The flags of every side-channel send (pure): reliable, plus AutoRestartBrokenSession with `send_auto_restart` on.
/// Off: build 22 (reliable only).
fn send_flags(auto_restart: bool) -> i32 {
    if auto_restart { SEND_RELIABLE | SEND_AUTO_RESTART } else { SEND_RELIABLE }
}

/// The resolved `ISteamNetworkingMessages` interface plus the flat methods we use. Created once on
/// the co-op driver thread ([`crate::coop`]) and used only there — it holds raw pointers, so it is
/// `!Send` and must never cross threads.
pub struct Networking {
    iface: *mut c_void,
    send: SendMessageToUserFn,
    receive: ReceiveMessagesFn,
    accept: AcceptSessionFn,
    /// `CloseSessionWithUser`, optional: a DLL without it runs the links unclosed (the send flag still restarts a broken
    /// session, live switch `send_auto_restart`).
    close: Option<CloseSessionFn>,
}

/// Whether the "no close" line was written (once per process).
static CLOSE_MISSING_LOGGED: AtomicBool = AtomicBool::new(false);

impl Networking {
    /// Resolve the interface accessor + flat methods against the already-loaded `steam_api64.dll`.
    /// `None` (with a logged reason) if Steam isn't up yet or a required export is missing — the caller treats
    /// that as "side-channel unavailable" and degrades, never aborts. `CloseSessionWithUser` is bound too since
    /// docs/plans/2026-12-07b/06-rejoin-in-place-link.md (every link end closes the session it opened, live switch
    /// `link_lifecycle`; test 8 left a failed session to a partner who had quit, and every send of the next link to
    /// that partner was refused); it is optional: missing, one line and the links run unclosed.
    pub fn resolve() -> Option<Networking> {
        let module = match unsafe { GetModuleHandleA(s!("steam_api64.dll")) } {
            Ok(m) => m,
            Err(e) => {
                log::warn!("steam: steam_api64.dll not loaded ({e}); no networking");
                return None;
            }
        };
        let (accessor, version) = resolve_net_accessor(module)?;
        // SAFETY: `accessor` is a resolved Steam export taking no args; calling it is the documented
        // way to obtain the interface pointer. Null means Steam isn't initialized yet.
        let iface = unsafe { accessor() };
        if iface.is_null() {
            log::warn!("steam: networking accessor returned null (Steam not initialized yet)");
            return None;
        }
        // SAFETY: each resolved address has the documented flat-API signature on the type; transmuting
        // from `usize` is the standard GetProcAddress binding (same as rung 1 / input.rs / saves.rs).
        // A missing export is named in the log (the "re-derive after a Steam update" scenario the
        // module doc is for) rather than degrading anonymously.
        let send: SendMessageToUserFn = unsafe {
            std::mem::transmute(resolve_method(module, "SendMessageToUser", s!("SteamAPI_ISteamNetworkingMessages_SendMessageToUser"))?)
        };
        let receive: ReceiveMessagesFn = unsafe {
            std::mem::transmute(resolve_method(module, "ReceiveMessagesOnChannel", s!("SteamAPI_ISteamNetworkingMessages_ReceiveMessagesOnChannel"))?)
        };
        let accept: AcceptSessionFn = unsafe {
            std::mem::transmute(resolve_method(module, "AcceptSessionWithUser", s!("SteamAPI_ISteamNetworkingMessages_AcceptSessionWithUser"))?)
        };
        // SAFETY: the resolved address has the documented flat-API signature on the type (as the three above).
        let close = proc_addr(module, s!("SteamAPI_ISteamNetworkingMessages_CloseSessionWithUser"))
            .map(|addr| unsafe { std::mem::transmute::<usize, CloseSessionFn>(addr) });
        if close.is_none() && !CLOSE_MISSING_LOGGED.swap(true, Ordering::Relaxed) {
            log::warn!(
                "steam: networking export ISteamNetworkingMessages_CloseSessionWithUser not found; links are not closed (the send flag still restarts a broken session)"
            );
        }
        log::info!("steam: networking ready (SteamAPI_SteamNetworkingMessages_SteamAPI_v{version:03})");
        Some(Networking { iface, send, receive, accept, close })
    }

    /// Proactively accept a P2P session with a known peer, so an incoming message establishes without
    /// us pumping the `SteamNetworkingMessagesSessionRequest_t` callback (we know who the peer is).
    pub fn accept_session(&self, peer: u64) -> bool {
        let identity = SteamNetworkingIdentity::for_steam_id(peer);
        // SAFETY: `self.accept` is the resolved flat method; `identity` is a valid SteamID identity.
        unsafe { (self.accept)(self.iface, &identity) }
    }

    /// Close our side-channel session with `peer` (`CloseSessionWithUser`; live switch `link_lifecycle`): Steam frees
    /// it, and the next send or accept starts a new one. False when the export is not bound (or Steam answered false).
    pub fn close_session(&self, peer: u64) -> bool {
        let Some(close) = self.close else { return false };
        let identity = SteamNetworkingIdentity::for_steam_id(peer);
        // SAFETY: the resolved flat method, called with the ISteamNetworkingMessages pointer it belongs to (the folded
        // stub dispatches on that pointer's vtable); `identity` is a valid SteamID identity.
        unsafe { close(self.iface, &identity) }
    }

    /// Send one encoded frame to `peer` on our channel (reliable). Returns Steam's answer, the `EResult` of
    /// `SendMessageToUser` ([`RESULT_OK`] = accepted for delivery; the rejoin probe, live switch `rejoin_watch`, reads
    /// the failures' codes); a non-OK result is logged at `debug` (the `Peer` self-heals) so a transient
    /// failure can't spam the log or feed back into log-forwarding.
    pub fn send_code(&self, peer: u64, bytes: &[u8]) -> i32 {
        // Our control frames are tiny; a >4 GiB frame (impossible here) would truncate the u32 length
        // below. Pin the invariant so a future caller that hands in a huge buffer fails loudly in diag
        // rather than silently corrupting the frame length.
        debug_assert!(bytes.len() <= u32::MAX as usize, "side-channel frame exceeds u32 length");
        let identity = SteamNetworkingIdentity::for_steam_id(peer);
        let flags = send_flags(crate::solo_rules::live_send_auto_restart());
        // SAFETY: resolved flat method; `identity` outlives the call, `bytes` is a valid slice.
        let result = unsafe {
            (self.send)(
                self.iface,
                &identity,
                bytes.as_ptr() as *const c_void,
                bytes.len() as u32,
                flags,
                SIDE_CHANNEL,
            )
        };
        if result != RESULT_OK {
            log::debug!("steam: SendMessageToUser -> EResult {result} (peer {})", peer_tag(peer));
            return result;
        }
        crate::net_trace::on_side_frame(false, peer, bytes);
        result
    }

    /// Drain pending frames on our channel, each tagged with its real sender's SteamID. Copies every
    /// payload out and releases the Steam-owned message before returning, so nothing leaks and no
    /// pointer outlives this call. Messages from a non-SteamID identity are dropped.
    pub fn receive(&self) -> Vec<(u64, Vec<u8>)> {
        let mut out = Vec::new();
        for _ in 0..RECV_MAX_CALLS {
            let mut msgs: [*mut SteamNetworkingMessage; RECV_BATCH] = [std::ptr::null_mut(); RECV_BATCH];
            // SAFETY: resolved flat method; `msgs` is a valid out-array of `RECV_BATCH` pointers.
            let n = unsafe { (self.receive)(self.iface, SIDE_CHANNEL, msgs.as_mut_ptr(), RECV_BATCH as i32) };
            if n <= 0 {
                break;
            }
            let n = (n as usize).min(RECV_BATCH);
            for &msg in &msgs[..n] {
                if msg.is_null() {
                    continue;
                }
                // SAFETY: a non-null message Steam just handed us. Read every field we need into owned
                // values FIRST (release frees `m_pData`, invalidating any borrow), then hand it back.
                unsafe {
                    let data = (*msg).data;
                    let size = (*msg).size;
                    let sender = (*msg).identity_peer.steam_id();
                    let release = (*msg).pfn_release;
                    if let Some(sender) = sender
                        && !data.is_null()
                        && size > 0
                        && size <= MAX_FRAME
                    {
                        let bytes =
                            std::slice::from_raw_parts(data as *const u8, size as usize).to_vec();
                        crate::net_trace::on_side_frame(true, sender, &bytes);
                        out.push((sender, bytes));
                    }
                    match release {
                        Some(release) => release(msg),
                        // Steam always populates m_pfnRelease; a null would leak this message + its
                        // payload for the process lifetime, so surface the anomaly rather than hide it.
                        None => log::debug!("steam: received message with null m_pfnRelease; leaked"),
                    }
                }
            }
            if n < RECV_BATCH {
                break; // fewer than a full batch => the channel is drained
            }
        }
        out
    }
}

/// `GetProcAddress` as a plain address, for transmuting to a typed flat-API fn. `None` if absent.
fn proc_addr(module: HMODULE, name: PCSTR) -> Option<usize> {
    unsafe { GetProcAddress(module, name) }.map(|p| p as usize)
}

/// Resolve one required flat method, logging *which* export is missing on failure (so a Steam SDK
/// rename names the culprit instead of degrading anonymously). `label` is the short method name for
/// the log; `name` is the full exported symbol.
fn resolve_method(module: HMODULE, label: &str, name: PCSTR) -> Option<usize> {
    let addr = proc_addr(module, name);
    if addr.is_none() {
        log::warn!("steam: networking export ISteamNetworkingMessages_{label} not found (Steam SDK rename?)");
    }
    addr
}

/// Probe `SteamAPI_SteamNetworkingMessages_SteamAPI_vNNN` from the highest candidate version down,
/// returning the first that resolves (and its version, for the log line) — mirrors the rung-1
/// [`resolve_user_accessor`].
fn resolve_net_accessor(module: HMODULE) -> Option<(NetMessagesAccessor, u32)> {
    for version in (NET_IFACE_VERSION_MIN..=NET_IFACE_VERSION_MAX).rev() {
        let name = CString::new(format!("SteamAPI_SteamNetworkingMessages_SteamAPI_v{version:03}")).ok()?;
        if let Some(addr) = proc_addr(module, PCSTR(name.as_ptr() as *const u8)) {
            // SAFETY: resolved export; the accessor's ABI is the flat-API one declared on the type.
            let accessor: NetMessagesAccessor = unsafe { std::mem::transmute(addr) };
            return Some((accessor, version));
        }
    }
    None
}

// ===================================================================================================
// Rung 4: Steam matchmaking lobbies — password-keyed discovery, POLL-BASED.
//
//   *** Triggered on demand by the in-overlay Open World / Join world actions (`crate::coop::host` /
//       `crate::coop::join`), not at launch. The rig PROVED the mechanism: an in-process `CreateLobby`
//       succeeds and its `SteamAPICall_t` resolves cleanly when *polled* via `ISteamUtils` (see
//       `run_lobby_callback_probe`). RIG-VERIFY still open: the joiner-finds-host leg across two
//       machines (the `GetLobbyByIndex`/`GetLobbyOwner` pre-join reads below), confirmed by the
//       two-player friend test. See docs/COOP-CONNECTION.md rung-4. ***
//
// This is the ONLY way two players pair — the manual peer-SteamID entry is gone. The role is the
// user's **choice** ([`LobbyIntent`]), not derived: a host CREATEs the one lobby (after a best-effort
// list to confirm none exists) + publishes the password/version data; a joiner LISTs lobbies filtered
// by `hash(password)`, JOINs a match, and reads the host from the lobby owner. The resolved peer +
// chosen `is_host` seed the rung-2 side-channel (`crate::coop`) — lobbies are *discovery*, not a new
// transport.
//
// ## Why poll-based, not call-results (the rig-proven lesson)
// Lobbies are inherently **async**: `CreateLobby`/`RequestLobbyList`/`JoinLobby` each return a
// `SteamAPICall_t`. The SDK offers two ways to get the result: register a `CCallbackBase` call-result
// (delivered by Steam's `RunCallbacks` pump), or POLL the handle via `ISteamUtils`
// (`IsAPICallCompleted` → `GetAPICallResult`). We POLL. The rig proved that registering a call-result
// on a handle we also poll is a trap: ELDEN RING pumps Steam via `RunCallbacks` and consumes the
// handle first, so our later poll then sees `InvalidHandle`. Poll-only sidesteps Steam's dispatch
// entirely (the same poll-not-pump discipline as rungs 1-3) and runs the whole flow on the co-op
// driver thread — so there are no call-result FFI thunks and no cross-thread shared state here.
//
// ## Clean-room note
// The `SteamAPI_*` flat names, the callback ids, and the result-struct fields below are all from the
// **public** Steamworks SDK headers (`isteammatchmaking.h`, `isteamutils.h`) — public knowledge like
// the rest of the flat API we bind, not from disassembling anything. Re-derive the export names after
// a Steam update with:
//   x86_64-w64-mingw32-objdump -p "ELDEN RING/Game/steam_api64.dll" | grep -E 'ISteamMatchmaking|SteamMatchmaking_v|ISteamUtils|SteamUtils_v'
//
// RIG-VERIFY checklist (each marked inline too): the matchmaking + utils accessor versions; the
// callback-struct packing (we read these structs out of `GetAPICallResult`); and the headline
// two-player question — does a joiner's filtered list find the host's freshly-tagged lobby.

/// A Steamworks async-call handle (`SteamAPICall_t`); `0` is `k_uAPICallInvalid`.
type SteamAPICall = u64;
const API_CALL_INVALID: SteamAPICall = 0;
/// `k_EResultOK` — success for `LobbyCreated_t::m_eResult` (same value as the networking `RESULT_OK`,
/// repeated with the lobby-specific name for legibility).
const E_RESULT_OK: i32 = 1;

/// `k_EChatRoomEnterResponseSuccess` — `LobbyEnter_t::m_EChatRoomEnterResponse` value for a successful
/// entry. Any other value (full, doesn't-exist, not-allowed, banned, …) means we did not actually join,
/// even though the call-result read itself succeeded.
const E_CHAT_ROOM_ENTER_RESPONSE_SUCCESS: u32 = 1;

/// `ELobbyType::k_ELobbyTypePublic` — listed in `RequestLobbyList`, so the password filter can find it.
const ELOBBY_TYPE_PUBLIC: i32 = 2;
/// `ELobbyComparison::k_ELobbyComparisonEqual` — exact-match the password-hash filter.
const ELOBBY_CMP_EQUAL: i32 = 0;
/// Two players per co-op lobby.
const LOBBY_MAX_MEMBERS: i32 = 2;

/// Lobby-data keys. `usc_pw` carries the password hash (the joiner filters on it); `usc_ver` carries
/// our protocol version (informational — a cross-version mismatch is caught later in the rung-2
/// handshake, not by the filter, so an old client can still find + report it).
const LOBBY_KEY_PASSWORD: &str = "usc_pw";
const LOBBY_KEY_VERSION: &str = "usc_ver";
/// The host game's own Steam lobby (fork, 2026-12-01): the game's session IS a Steam lobby — the
/// host's create calls `ISteamMatchmaking::CreateLobby` and keeps the id at `SessionSteam+0x568`, and a
/// joiner's join calls `JoinLobby` on the 8-byte join data. The host publishes that id here (hex) on our
/// password lobby; the joiner reads it to build its join data. See `GAME_LOBBY_TO_PUBLISH`.
const LOBBY_KEY_GAME: &str = "usc_game";
/// Spec 2026-12-08 02 (PORT item 144): how many times the host reopened its world for a kicked partner (decimal). A refused
/// guest waits for it (or a new `usc_game`) before its next try. A build 24 game never reads it.
const LOBBY_KEY_REOPEN: &str = "usc_reopen";
/// Host: its reopen count (game thread writes, the co-op driver thread publishes it when changed).
static REOPENS: AtomicU32 = AtomicU32::new(0);
/// Host: the count last published and the lobby it went on (a new lobby gets it again).
static REOPEN_PUBLISHED: AtomicU32 = AtomicU32::new(u32::MAX);
static REOPEN_LOBBY: AtomicU64 = AtomicU64::new(0);
/// Joiner: the count last read off our lobby (`u32::MAX`: none read; unset reads as none).
static REOPEN_FROM_HOST: AtomicU32 = AtomicU32::new(u32::MAX);

/// Host, game thread: the world is reopened for a kicked partner; returns the new count it publishes.
pub fn note_reopen() -> u32 {
    REOPENS.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
}

/// Joiner: the host's reopen count as last read (`u32::MAX`: none).
pub fn reopen_from_host() -> u32 {
    REOPEN_FROM_HOST.load(Ordering::Relaxed)
}

/// Host: the game's own session lobby id to publish on our lobby (0 = none yet). Written by the
/// game-thread session probe once the host's game session is up; read by the co-op driver thread.
pub static GAME_LOBBY_TO_PUBLISH: AtomicU64 = AtomicU64::new(0);
/// Joiner: the host game's session lobby id read off our lobby (0 = not seen yet). Written by the
/// co-op driver thread; read by the game-thread join driver. With the live switch `session_repeat` on,
/// [`FROM_HOST`] takes its place (and that of the two other `_FROM_HOST` statics): read it through
/// [`game_lobby_from_host`].
pub static GAME_LOBBY_FROM_HOST: AtomicU64 = AtomicU64::new(0);

/// Live switch `session_repeat` (read on the co-op driver thread and the game thread: an atomic).
fn session_repeat() -> bool {
    crate::solo_rules::live(crate::solo_rules::Live::SessionRepeat)
}

/// Joiner, under `session_repeat`: what the host published on our lobby, with the side-channel generation
/// that read it: `(generation, usc_game id, usc_dest, usc_reset)`. Written by the co-op driver thread on
/// every exchange; a reader only believes it while that generation is still the current one, so a value
/// of a lobby this game already left (or of the session before a new F9) is never used for a join.
/// 2026-12-04 guest log: a dead session's values were read 66 s after it ended.
static FROM_HOST: std::sync::Mutex<(u64, u64, Option<String>, u32)> = std::sync::Mutex::new((0, 0, None, u32::MAX));

/// What [`FROM_HOST`] holds for a reader of side-channel generation `now`: its values in its own
/// generation, "nothing read" otherwise.
fn from_host_in(stored: &(u64, u64, Option<String>, u32), now: u64) -> (u64, Option<String>, u32) {
    if stored.0 == now && now != 0 { (stored.1, stored.2.clone(), stored.3) } else { (0, None, u32::MAX) }
}

fn from_host_now() -> (u64, Option<String>, u32) {
    let stored = FROM_HOST.lock().unwrap_or_else(|e| e.into_inner());
    from_host_in(&stored, crate::coop::generation())
}

/// Joiner: the host game's session lobby id (0 = none: not read yet, withdrawn, or another lobby's).
pub fn game_lobby_from_host() -> u64 {
    if session_repeat() { from_host_now().0 } else { GAME_LOBBY_FROM_HOST.load(Ordering::Relaxed) }
}

/// Joiner: the host player's place as published (`usc_dest`), if any.
pub fn host_dest_from_host() -> Option<String> {
    if session_repeat() { from_host_now().1 } else { HOST_DEST_FROM_HOST.lock().ok().and_then(|d| d.clone()) }
}

/// Joiner: the host's world reset count (`u32::MAX` = none read).
pub fn world_resets_from_host() -> u32 {
    if session_repeat() { from_host_now().2 } else { WORLD_RESETS_FROM_HOST.load(Ordering::Relaxed) }
}

/// Host, game thread: this game's session ended. What it published for joiners is withdrawn (the co-op
/// driver thread then writes `usc_game=0` and an empty `usc_dest` on the lobby it keeps), and "pass time"
/// requests not yet applied are dropped. The per-guest last-seen texts stay: a request already applied
/// must not run again for the next session.
pub fn host_session_ended() {
    GAME_LOBBY_TO_PUBLISH.store(0, Ordering::Relaxed);
    if let Ok(mut d) = HOST_DEST_TO_PUBLISH.lock() {
        *d = None;
    }
    if let Ok(mut q) = PASS_TIME_FROM_GUESTS.lock() {
        q.clear();
    }
}

/// Host: what to write as `usc_game` now, if anything: nothing while unchanged, "0" to withdraw, else the
/// id in hex.
fn game_lobby_publish(to_publish: u64, last: u64) -> Option<String> {
    if to_publish == last {
        None
    } else if to_publish == 0 {
        Some("0".to_string())
    } else {
        Some(format!("{to_publish:x}"))
    }
}

/// A host's existence check that found a lobby with its password: wait for it to leave the list, or fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HostExists {
    Wait,
    Fail,
}

/// How long a host's existence check waits for a listed lobby to go away. Valve's list keeps a lobby
/// for a few seconds after its owner left it: 2026-12-02 host log, twice "already open" in the frame after a leave.
const HOST_EXISTS_WAIT: Duration = Duration::from_secs(8);
/// The same wait for a host whose own lobby was lost within [`OWN_LOBBY_LOST_RECENT`] (docs/plans/2026-12-07b/06-rejoin-
/// in-place-link.md, live switch `rejoin_retry`): the listed lobby is most likely its old one, which Steam may hand to
/// the guest for a while before it goes.
const HOST_EXISTS_WAIT_AFTER_LOSS: Duration = Duration::from_secs(30);
/// How recent an own lost lobby makes the longer wait.
const OWN_LOBBY_LOST_RECENT: Duration = Duration::from_secs(60);

/// `own_lost_recently`: `rejoin_retry` on and this process's own lobby lost within [`OWN_LOBBY_LOST_RECENT`].
fn host_exists_verdict(first_seen: Instant, now: Instant, own_lost_recently: bool) -> HostExists {
    let wait = if own_lost_recently { HOST_EXISTS_WAIT_AFTER_LOSS } else { HOST_EXISTS_WAIT };
    if now.saturating_duration_since(first_seen) >= wait { HostExists::Fail } else { HostExists::Wait }
}
/// Fork (2026-12-01): hook the game's `SteamAPI_Shutdown` call so the side channel stops (its driver
/// threads exit) **before** Steam shuts down. A game closed with the side channel open (window X, Return
/// to Desktop) otherwise crashed in `steam_api64.dll` during shutdown: a driver thread called into the
/// already unloaded Steam client. Waits up to 3 s; logs what it did. Install once at boot.
pub fn install_shutdown_hook() {
    use ilhook::x64::{CallbackOption, HookFlags, Registers};
    // SAFETY: the game loaded steam_api64 at start; GetProcAddress on a loaded module.
    let Ok(module) = (unsafe { GetModuleHandleA(s!("steam_api64.dll")) }) else {
        log::warn!("steam: steam_api64.dll not loaded; no shutdown hook");
        return;
    };
    let Some(proc) = (unsafe { GetProcAddress(module, s!("SteamAPI_Shutdown")) }) else {
        log::warn!("steam: SteamAPI_Shutdown not exported; no shutdown hook");
        return;
    };
    let addr = proc as usize;
    // SAFETY: an exported function's entry in a loaded module; the detour only signals our own threads
    // and waits, then the original runs unchanged.
    let hook = unsafe {
        crate::hook::place_jmp_back(
            "steam: the shutdown hook",
            addr,
            |_regs: *mut Registers| {
                let _ = std::panic::catch_unwind(|| {
                    let left = crate::coop::shutdown_and_wait(Duration::from_secs(3));
                    log::info!("steam: SteamAPI_Shutdown — side channel stopped first ({left} driver thread(s) still alive)");
                });
            },
            CallbackOption::None,
            HookFlags::empty(),
        )
    };
    match hook {
        Ok(h) => {
            std::mem::forget(h);
            log::info!("steam: shutdown hook installed at SteamAPI_Shutdown {addr:#x}");
        }
        Err(e) => log::warn!("steam: shutdown hook failed: {e:?}"),
    }
}

/// The host player's place, for the joiner's reload into the host's world (fork, 2026-12-01): text
/// `"<block i32 hex>:<x>:<y>:<z>"` (the block the host stands in and its Havok position in that block).
/// An unmodded join writes the destination into GameMan (`+0xac8` map, `+0xacc..` position) from its
/// join info (`0x1406FC820`); the driven join has none, so the host publishes its own place here.
const LOBBY_KEY_DEST: &str = "usc_dest";
/// Host: the place to publish (written by the game thread, read by the co-op driver thread).
pub static HOST_DEST_TO_PUBLISH: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// Joiner: the host's place read off our lobby (written by the co-op driver thread, read by the game
/// thread's join hooks).
pub static HOST_DEST_FROM_HOST: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// Fork (2026-12-01): world resets. The host publishes how many world resets it has done
/// (`usc_reset`, lobby data); each guest publishes how many times it rested (`usc_rest`, its member
/// data). The game thread (solo_rules) bumps the `_TO_PUBLISH` counters and reads the `_FROM_` ones.
const LOBBY_KEY_RESET: &str = "usc_reset";
const MEMBER_KEY_REST: &str = "usc_rest";
pub static WORLD_RESETS_TO_PUBLISH: AtomicU32 = AtomicU32::new(0);
pub static WORLD_RESETS_FROM_HOST: AtomicU32 = AtomicU32::new(u32::MAX);
pub static GUEST_RESTS_TO_PUBLISH: AtomicU32 = AtomicU32::new(0);
/// Host: the sum of every guest's published rest count (u32::MAX = none read yet).
pub static GUEST_RESTS_FROM_GUESTS: AtomicU32 = AtomicU32::new(u32::MAX);
/// Fork (2026-12-03; owner: "Passing time at a grace as the guest should pass the time on the host's world"): a
/// guest publishes its last "pass time" request (`usc_time`, member data, text `"<seq>:<hour>:<minute>:<second>"`);
/// the host's game sets that time (solo_feel.rs), and the game's own clock packet 0x53 brings it to every guest.
const MEMBER_KEY_TIME: &str = "usc_time";
/// Guest: the request to publish (written by the game thread).
pub static PASS_TIME_TO_PUBLISH: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
/// Host: requests read off the guests' member data, not yet applied: (the guest's peer tag, (hour, minute, second)).
pub static PASS_TIME_FROM_GUESTS: std::sync::Mutex<Vec<(String, unseamless_core::pass_time::Hms)>> = std::sync::Mutex::new(Vec::new());
/// Host: the last `usc_time` text seen per guest (a changed text is a new request).
static PASS_TIME_SEEN: std::sync::Mutex<Option<std::collections::HashMap<u64, String>>> = std::sync::Mutex::new(None);
/// Guest: the last `usc_time` text published.
static PASS_TIME_PUBLISHED: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// `"<seq>:<hour>:<minute>:<second>"` -> (hour, minute, second), each in range.
fn parse_pass_time(text: &str) -> Option<(u32, u32, u32)> {
    let mut it = text.trim().split(':').skip(1).map(|v| v.parse::<u32>().ok());
    let (h, m, s) = (it.next()??, it.next()??, it.next()??);
    (h < 24 && m < 60 && s < 60).then_some((h, m, s))
}
/// How often the session loop exchanges [`LOBBY_KEY_GAME`].
const GAME_LOBBY_EXCHANGE: Duration = Duration::from_secs(1);
/// Build identity (docs/plans/2026-12-04/05-build-identity-licence-publish.md): the host's token as lobby data, a
/// guest's as its member data. Never cleared while the lobby lives.
const LOBBY_KEY_BUILD: &str = "usc_build";
const MEMBER_KEY_BUILD: &str = "usc_build";
/// How often the build tokens are published (until confirmed) and read ([`LobbyDiscovery::exchange_build`]).
const BUILD_EXCHANGE: Duration = Duration::from_secs(1);

/// Lobby call-result callback ids (`k_iSteamMatchmakingCallbacks` = 500, plus the per-struct offset
/// from `isteammatchmaking.h`). Steam routes a result to the registered object whose `m_iCallback`
/// matches, so these must be exact.
const CB_LOBBY_CREATED: i32 = 500 + 13; // LobbyCreated_t
const CB_LOBBY_MATCH_LIST: i32 = 500 + 10; // LobbyMatchList_t
const CB_LOBBY_ENTER: i32 = 500 + 4; // LobbyEnter_t

/// Descending probe window for `SteamAPI_SteamMatchmaking_vNNN` (current export `v009`; window
/// self-heals a future bump, like the rung-1/2 accessors). RIG-VERIFY the exact version with objdump.
const MM_IFACE_VERSION_MIN: u32 = 5;
const MM_IFACE_VERSION_MAX: u32 = 15;

// --- The three lobby call-result structs (public POD from `isteammatchmaking.h`) -------------------
// Named without the Steamworks `_t` suffix (Rust naming); the original names are in the comments. The
// SDK packs callback structs to 8 on 64-bit (`VALVE_CALLBACK_PACK_LARGE`), which matches Rust's natural
// `repr(C)` layout here — pinned by the compile-time asserts below.

/// `LobbyCreated_t` — host's `CreateLobby` result.
#[repr(C)]
struct LobbyCreated {
    result: i32, // m_eResult       @0
    lobby: u64,  // m_ulSteamIDLobby @8 (u64 8-aligns to 8 → 4 bytes padding at @4)
}

/// `LobbyMatchList_t` — joiner's `RequestLobbyList` result.
#[repr(C)]
struct LobbyMatchList {
    matching: u32, // m_nLobbiesMatching @0
}

/// `LobbyEnter_t` — joiner's `JoinLobby` result. We only read the lobby id (then `GetLobbyOwner`).
#[repr(C)]
struct LobbyEnter {
    lobby: u64,            // m_ulSteamIDLobby         @0
    chat_permissions: u32, // m_rgfChatPermissions    @8
    // `m_bLocked` @12. Typed `u8`, not `bool`: `read_result` has Steam memcpy the raw result bytes into
    // this struct, and a byte other than 0/1 landing in a Rust `bool` is instant UB even if never read.
    locked: u8,
    enter_response: u32, // m_EChatRoomEnterResponse  @16
}

// RIG-VERIFY: these match the public-SDK pack(8) layout; a skew is silent UB (we read Steam-owned
// memory by these offsets), so pin them at compile time like the networking structs above.
const _: () = {
    assert!(size_of::<LobbyCreated>() == 16);
    assert!(std::mem::offset_of!(LobbyCreated, lobby) == 8);
    assert!(size_of::<LobbyMatchList>() == 4);
    assert!(size_of::<LobbyEnter>() == 24);
    assert!(std::mem::offset_of!(LobbyEnter, lobby) == 0);
};

// --- ISteamMatchmaking flat methods ----------------------------------------------------------------

type MatchmakingAccessor = unsafe extern "C" fn() -> *mut c_void;
type CreateLobbyFn = unsafe extern "C" fn(*mut c_void, i32, i32) -> SteamAPICall;
type SetLobbyDataFn = unsafe extern "C" fn(*mut c_void, u64, *const c_char, *const c_char) -> bool;
type GetLobbyDataFn = unsafe extern "C" fn(*mut c_void, u64, *const c_char) -> *const c_char;
type AddListStringFilterFn = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, i32);
type RequestLobbyListFn = unsafe extern "C" fn(*mut c_void) -> SteamAPICall;
type GetLobbyByIndexFn = unsafe extern "C" fn(*mut c_void, i32) -> u64;
type JoinLobbyFn = unsafe extern "C" fn(*mut c_void, u64) -> SteamAPICall;
type LeaveLobbyFn = unsafe extern "C" fn(*mut c_void, u64);
type GetLobbyOwnerFn = unsafe extern "C" fn(*mut c_void, u64) -> u64;
type GetNumLobbyMembersFn = unsafe extern "C" fn(*mut c_void, u64) -> i32;
type GetLobbyMemberByIndexFn = unsafe extern "C" fn(*mut c_void, u64, i32) -> u64;
type SetLobbyMemberDataFn = unsafe extern "C" fn(*mut c_void, u64, *const c_char, *const c_char);
type GetLobbyMemberDataFn = unsafe extern "C" fn(*mut c_void, u64, u64, *const c_char) -> *const c_char;

/// The resolved `ISteamMatchmaking` interface + the flat methods rung 4 uses. The whole poll-based
/// lobby flow lives on the single co-op driver thread (see [`LobbyDiscovery`]), so this never crosses
/// threads and needs no `Send`/`Sync` — we hold the raw `iface` only to pass it to the flat methods.
struct Matchmaking {
    iface: *mut c_void,
    create_lobby: CreateLobbyFn,
    set_lobby_data: SetLobbyDataFn,
    get_lobby_data: GetLobbyDataFn,
    add_filter: AddListStringFilterFn,
    request_list: RequestLobbyListFn,
    get_by_index: GetLobbyByIndexFn,
    join_lobby: JoinLobbyFn,
    leave_lobby: LeaveLobbyFn,
    get_lobby_owner: GetLobbyOwnerFn,
    get_num_members: GetNumLobbyMembersFn,
    get_member_by_index: GetLobbyMemberByIndexFn,
    set_member_data: SetLobbyMemberDataFn,
    get_member_data: GetLobbyMemberDataFn,
}

impl Matchmaking {
    /// Resolve the accessor + every flat method we need. `None` (logged) if Steam isn't up or any export
    /// is missing — the caller treats that as "lobby discovery unavailable" and degrades.
    fn resolve(module: HMODULE) -> Option<Matchmaking> {
        let (accessor, version) = resolve_matchmaking_accessor(module)?;
        // SAFETY: resolved accessor taking no args; null means Steam isn't initialized yet.
        let iface = unsafe { accessor() };
        if iface.is_null() {
            log::warn!("steam: matchmaking accessor returned null (Steam not initialized yet)");
            return None;
        }
        // RIG-VERIFY: flat names from the public Steamworks flat API; confirm against ER's bundled dll
        // (`objdump -p … | grep ISteamMatchmaking`). A missing one is named in the log below.
        // SAFETY (each transmute): the resolved address has the documented flat-API signature declared
        // on its fn type — the standard GetProcAddress binding used throughout this module.
        let create_lobby = unsafe { std::mem::transmute::<usize, CreateLobbyFn>(resolve_required(module, "SteamAPI_ISteamMatchmaking_CreateLobby", s!("SteamAPI_ISteamMatchmaking_CreateLobby"))?) };
        let set_lobby_data = unsafe { std::mem::transmute::<usize, SetLobbyDataFn>(resolve_required(module, "SteamAPI_ISteamMatchmaking_SetLobbyData", s!("SteamAPI_ISteamMatchmaking_SetLobbyData"))?) };
        let get_lobby_data = unsafe { std::mem::transmute::<usize, GetLobbyDataFn>(resolve_required(module, "SteamAPI_ISteamMatchmaking_GetLobbyData", s!("SteamAPI_ISteamMatchmaking_GetLobbyData"))?) };
        let add_filter = unsafe { std::mem::transmute::<usize, AddListStringFilterFn>(resolve_required(module, "SteamAPI_ISteamMatchmaking_AddRequestLobbyListStringFilter", s!("SteamAPI_ISteamMatchmaking_AddRequestLobbyListStringFilter"))?) };
        let request_list = unsafe { std::mem::transmute::<usize, RequestLobbyListFn>(resolve_required(module, "SteamAPI_ISteamMatchmaking_RequestLobbyList", s!("SteamAPI_ISteamMatchmaking_RequestLobbyList"))?) };
        let get_by_index = unsafe { std::mem::transmute::<usize, GetLobbyByIndexFn>(resolve_required(module, "SteamAPI_ISteamMatchmaking_GetLobbyByIndex", s!("SteamAPI_ISteamMatchmaking_GetLobbyByIndex"))?) };
        let join_lobby = unsafe { std::mem::transmute::<usize, JoinLobbyFn>(resolve_required(module, "SteamAPI_ISteamMatchmaking_JoinLobby", s!("SteamAPI_ISteamMatchmaking_JoinLobby"))?) };
        let leave_lobby = unsafe { std::mem::transmute::<usize, LeaveLobbyFn>(resolve_required(module, "SteamAPI_ISteamMatchmaking_LeaveLobby", s!("SteamAPI_ISteamMatchmaking_LeaveLobby"))?) };
        let get_lobby_owner = unsafe { std::mem::transmute::<usize, GetLobbyOwnerFn>(resolve_required(module, "SteamAPI_ISteamMatchmaking_GetLobbyOwner", s!("SteamAPI_ISteamMatchmaking_GetLobbyOwner"))?) };
        let get_num_members = unsafe { std::mem::transmute::<usize, GetNumLobbyMembersFn>(resolve_required(module, "SteamAPI_ISteamMatchmaking_GetNumLobbyMembers", s!("SteamAPI_ISteamMatchmaking_GetNumLobbyMembers"))?) };
        let get_member_by_index = unsafe { std::mem::transmute::<usize, GetLobbyMemberByIndexFn>(resolve_required(module, "SteamAPI_ISteamMatchmaking_GetLobbyMemberByIndex", s!("SteamAPI_ISteamMatchmaking_GetLobbyMemberByIndex"))?) };
        let set_member_data = unsafe { std::mem::transmute::<usize, SetLobbyMemberDataFn>(resolve_required(module, "SteamAPI_ISteamMatchmaking_SetLobbyMemberData", s!("SteamAPI_ISteamMatchmaking_SetLobbyMemberData"))?) };
        let get_member_data = unsafe { std::mem::transmute::<usize, GetLobbyMemberDataFn>(resolve_required(module, "SteamAPI_ISteamMatchmaking_GetLobbyMemberData", s!("SteamAPI_ISteamMatchmaking_GetLobbyMemberData"))?) };
        log::info!("steam: matchmaking ready (SteamAPI_SteamMatchmaking_v{version:03})");
        Some(Matchmaking {
            iface,
            create_lobby,
            set_lobby_data,
            get_lobby_data,
            add_filter,
            request_list,
            get_by_index,
            join_lobby,
            leave_lobby,
            get_lobby_owner,
            get_num_members,
            get_member_by_index,
            set_member_data,
            get_member_data,
        })
    }
}

/// Re-issue `RequestLobbyList` this often. Valve does not index a freshly-published lobby's data
/// instantly, so the first filtered list is often empty even when a host is already up — re-issue rather
/// than latch that as failure. The joiner re-lists on this cadence while searching for the host's lobby
/// (the host issues its one-shot existence-check list on it too). The `run_discovery` per-role timeout
/// is the real deadline.
const LOBBY_LIST_RETRY: Duration = Duration::from_secs(2);

/// Bounded budget for resolving a `CreateLobby` still in flight at teardown (see
/// [`LobbyDiscovery::leave_in_flight_create`]). `CreateLobby` normally resolves sub-second, so a few
/// short polls suffice; we cap the total wait (`CREATE_TEARDOWN_POLLS * CREATE_TEARDOWN_POLL_DELAY` ≈
/// 2 s) so a stuck call can't hang the exiting driver thread — past it we log and accept the rare
/// orphan rather than block unbounded.
const CREATE_TEARDOWN_POLLS: u32 = 20;
const CREATE_TEARDOWN_POLL_DELAY: Duration = Duration::from_millis(100);

/// Which side of the pairing the user chose. The role is **configured by the menu action** (Open World
/// ⇒ host, Join world ⇒ joiner), not derived from what discovery finds — so only the host ever creates
/// a lobby and there is no both-create race to resolve. See [`LobbyDiscovery`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LobbyIntent {
    /// Open World: confirm no lobby with this password exists, create one, and wait for a friend.
    Host,
    /// Join world: search for an existing lobby keyed on the password and enter it.
    Join,
}

/// One tick of [`LobbyDiscovery::poll`]. The co-op driver toasts/banners off these and seeds rung 2 on
/// `Resolved`.
pub enum LobbyResult {
    /// Still working toward a stable state (subject to the driver's setup timeout).
    Pending,
    /// Host only: the lobby is open and we're waiting for a friend to join. No timeout — a host stays
    /// open as long as the user leaves the world open.
    Hosting,
    /// The partner is resolved (with the role we played); hand it to the rung-2 side-channel.
    Resolved { peer: u64, is_host: bool },
    /// Discovery failed terminally; the plain-words reason is for the toast/log.
    Failed(String),
}

/// The internal pairing state machine. The entry state is set by [`LobbyIntent`]: a host confirms no
/// lobby exists then creates one; a joiner lists on a cadence until it finds one.
enum Role {
    /// Host: one filtered list out to confirm no lobby with this password already exists (a host that
    /// finds one errors out and tells the user to Join instead).
    HostChecking,
    /// Host: our `CreateLobby` is in flight (polled via [`Utils`]).
    Creating { call: SteamAPICall },
    /// Host: we own the lobby. Poll its members for the joiner.
    Hosting { lobby: u64 },
    /// Joiner: listing on a cadence for a matching lobby.
    JoinSeeking,
    /// Joiner: our `JoinLobby` is in flight; `lobby` is the one we're entering.
    Joining { call: SteamAPICall, lobby: u64 },
    /// Joiner: we entered a lobby. Poll `GetLobbyOwner` until the host id is populated.
    Joined { lobby: u64 },
}

/// Drives password-keyed lobby discovery to resolve the rung-2 peer, playing the role the user chose
/// ([`LobbyIntent`]). Construct with [`start`](LobbyDiscovery::start); the co-op driver calls
/// [`poll`](LobbyDiscovery::poll) each tick until it yields a terminal [`LobbyResult`].
///
/// Entirely poll-based and single-threaded (the co-op driver thread): each async lobby call returns a
/// `SteamAPICall_t` we poll via [`Utils`] (`IsAPICallCompleted`/`GetAPICallResult`), never registering a
/// `CCallbackBase` call-result — ELDEN RING's own `RunCallbacks` pump would consume the handle first and
/// leave our poll seeing `InvalidHandle` (the rig-proven lesson; see the rung-4 module comment).
///
/// ## Explicit roles (no both-create race)
/// The role is the user's choice, not derived: a host (Open World) creates the only lobby and a joiner
/// (Join world) enters it, so the two never both create. A host first issues a single best-effort list
/// to detect a friend who already hosted on this password (Valve indexing lag can miss a very recent
/// one — acceptable for that edge case); finding one is reported as a failure so the UI can say "Join
/// instead". The joiner reads the host from `GetLobbyOwner` post-join (owner metadata is only readable
/// once we are a member — see [`poll_owner`]). RIG-VERIFY: the joiner-finds-host leg on the two-player
/// rig (`GetLobbyByIndex`/`GetLobbyOwner` across machines).
pub struct LobbyDiscovery {
    mm: Matchmaking,
    utils: Utils,
    /// Our own SteamID — excludes us from the host's member scan (so a host resolves the *joiner*, not
    /// itself).
    self_id: u64,
    /// The `usc_pw` filter value (the password token), re-applied on each list retry (the filter is
    /// consumed per request).
    key: String,
    role: Role,
    /// A `RequestLobbyList` we've issued and are polling, if any (the SDK allows one in flight).
    list_call: Option<SteamAPICall>,
    /// When we last issued a `RequestLobbyList`, to pace retries to [`LOBBY_LIST_RETRY`].
    last_request: Option<Instant>,
    /// The game-lobby exchange (see [`LobbyDiscovery::exchange_game_lobby`]): the value last
    /// published (host) or seen (joiner), and when it last ran.
    game_lobby_last: u64,
    game_lobby_at: Option<Instant>,
    /// The last [`LOBBY_KEY_DEST`] published (host) or read (joiner).
    dest_last: String,
    /// The last `usc_reset` published (host) and `usc_rest` published (joiner).
    resets_last: u32,
    rests_last: u32,
    /// The side-channel generation of the co-op driver that owns this discovery (tags [`FROM_HOST`]).
    generation: u64,
    /// Host, `HostChecking`: when a lobby with our password was first seen listed (see [`host_exists_verdict`]),
    /// and whether the "still listed" line was logged for this discovery.
    host_match_since: Option<Instant>,
    host_match_logged: bool,
    /// Joiner: whether the first `usc_dest` read was logged.
    dest_logged: bool,
    /// The build exchange ([`LobbyDiscovery::exchange_build`]): when it last ran.
    build_at: Option<Instant>,
    /// Host: when `usc_build` was last written.
    build_pub_at: Option<Instant>,
    /// Host: `SetLobbyData` answered true. Guest: our token read back from our member data.
    build_sent: bool,
    /// Writes of our token made so far.
    build_writes: u32,
    /// Guest: exchange ticks that ended without a read-back.
    build_ticks: u32,
    /// [`build_check::observe`]'s counter: readings with the control key present and no token.
    build_absent: u32,
    /// Readings with a partner but neither its token nor its control key.
    build_blank: u32,
    /// Changes of the partner's reading this session has followed ([`build_check::count_change`]).
    build_changes: u32,
    /// The last reading of the partner's build.
    partner_build: Partner,
    /// Host (live switch `link_lifecycle`): a member whose link just ended at its goodbye or a give-up, passed over in
    /// our member list until it was seen gone once (or [`SKIP_MAX`] passed) — a leaving guest leaves our lobby only after
    /// its goodbye, and would otherwise be resolved again at once.
    skip: Option<Skip>,
    /// Joiner: a list returned this password's lobby at least once (a search that ends without entering it was
    /// refused, not empty).
    listed_once: bool,
}

/// A member of a host's lobby passed over until it is seen gone ([`LobbyDiscovery::skip_peer`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Skip {
    peer: u64,
    since: Instant,
}

/// A skipped member is passed over at most this long.
const SKIP_MAX: Duration = Duration::from_secs(30);
/// The skip lines (start, seen gone, 30 s passed), 20 a session per kind (door_watch::take_line).
const SKIP_LINES_MAX: u32 = 20;
static SKIP_START_LINES: AtomicU32 = AtomicU32::new(0);
static SKIP_GONE_LINES: AtomicU32 = AtomicU32::new(0);
static SKIP_TIMED_OUT_LINES: AtomicU32 = AtomicU32::new(0);

/// What a host's member scan does with its skipped member (pure).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SkipVerdict {
    /// Still listed, under 30 s: passed over.
    Skip,
    /// Not in the member list: the skip ends, a later entry of that player is a new partner.
    SeenGone,
    /// Listed for 30 s: the skip ends (a member Steam keeps listed may be a returning guest).
    TimedOut,
}

/// `present`: the skipped member is in this reading of the member list.
fn host_skip(skip: &Skip, present: bool, now: Instant) -> SkipVerdict {
    if !present {
        SkipVerdict::SeenGone
    } else if now.saturating_duration_since(skip.since) >= SKIP_MAX {
        SkipVerdict::TimedOut
    } else {
        SkipVerdict::Skip
    }
}

/// Leaving the Steam lobby is tied to the value's lifetime: the co-op driver owns the `LobbyDiscovery`
/// for the whole session and *every* exit path drops it, so the lobby is left exactly once, on any
/// teardown, without a call site having to remember. Single-threaded (the driver thread), so no
/// cross-thread concern.
impl Drop for LobbyDiscovery {
    fn drop(&mut self) {
        self.leave();
    }
}

impl LobbyDiscovery {
    /// Bind matchmaking + utils against the already-loaded `steam_api64.dll` and start discovery in the
    /// entry state for `intent` (host ⇒ `HostChecking`, joiner ⇒ `JoinSeeking`). `None` (logged) if the
    /// Steam binding isn't available — the caller degrades. `self_id` is our own resolved SteamID (rung
    /// 1), which the caller has already waited for.
    pub fn start(self_id: u64, password: &str, intent: LobbyIntent, generation: u64) -> Option<LobbyDiscovery> {
        // SAFETY: borrow the already-loaded module handle (same as rung 1/2); not-found means Steam
        // hasn't loaded yet.
        let module = match unsafe { GetModuleHandleA(s!("steam_api64.dll")) } {
            Ok(m) => m,
            Err(e) => {
                log::warn!("steam: steam_api64.dll not loaded ({e}); no lobby discovery");
                return None;
            }
        };
        let mm = Matchmaking::resolve(module)?;
        let utils = Utils::resolve(module)?;
        let role = match intent {
            LobbyIntent::Host => Role::HostChecking,
            LobbyIntent::Join => Role::JoinSeeking,
        };
        Some(LobbyDiscovery {
            mm,
            utils,
            self_id,
            key: password_lobby_key(password),
            role,
            list_call: None,
            last_request: None,
            game_lobby_last: 0,
            game_lobby_at: None,
            dest_last: String::new(),
            resets_last: u32::MAX,
            rests_last: u32::MAX,
            generation,
            host_match_since: None,
            host_match_logged: false,
            dest_logged: false,
            build_at: None,
            build_pub_at: None,
            build_sent: false,
            build_writes: 0,
            build_ticks: 0,
            build_absent: 0,
            build_blank: 0,
            build_changes: 0,
            partner_build: Partner::Unknown,
            skip: None,
            listed_once: false,
        })
    }

    /// Host (live switch `link_lifecycle`): pass over `peer` in our member list until it was seen gone once, or for
    /// [`SKIP_MAX`] (docs/plans/2026-12-07b/06-rejoin-in-place-link.md): its link ended at its goodbye or a give-up.
    pub fn skip_peer(&mut self, peer: u64) {
        self.skip = Some(Skip { peer, since: Instant::now() });
        if crate::door_watch::take_line(&SKIP_START_LINES, SKIP_LINES_MAX, "coop: skipping a member") {
            log::info!("coop: skipping {} in our lobby until it is seen gone (or 30 s)", peer_tag(peer));
        }
    }

    /// Joiner: whether a list returned this password's lobby at least once in this search.
    pub fn listed_once(&self) -> bool {
        self.listed_once
    }

    /// Whether the lobby this discovery holds is owned by this player (`GetLobbyOwner`): `None` with no lobby, or when
    /// Steam answers no owner (it does when this player is no longer a member).
    pub fn owner_is_self(&self) -> Option<bool> {
        let (Role::Hosting { lobby } | Role::Joined { lobby }) = self.role else { return None };
        // SAFETY: resolved flat method; `iface` read-only.
        let owner = unsafe { (self.mm.get_lobby_owner)(self.mm.iface, lobby) };
        (owner != 0).then_some(owner == self.self_id)
    }

    /// Host: whether `peer` is still a member of our lobby (any other role: true, there is nothing to ask).
    pub fn peer_present(&self, peer: u64) -> bool {
        let Role::Hosting { lobby } = self.role else { return true };
        // SAFETY: resolved flat methods on our own lobby; `iface` read-only.
        let count = unsafe { (self.mm.get_num_members)(self.mm.iface, lobby) };
        (0..count.max(0)).any(|i| unsafe { (self.mm.get_member_by_index)(self.mm.iface, lobby, i) } == peer)
    }

    /// Exchange the host game's session lobby id over our lobby's data, at most once per
    /// [`GAME_LOBBY_EXCHANGE`]. Host (owner of our lobby): publish [`GAME_LOBBY_TO_PUBLISH`] as
    /// `usc_game` when it changes. Joiner (member): read `usc_game` into [`GAME_LOBBY_FROM_HOST`]. Called
    /// from the session loop after discovery resolved (the role still names our lobby). Best-effort: a
    /// missing value just means the joiner keeps waiting / falls back.
    pub fn exchange_game_lobby(&mut self) {
        if self.game_lobby_at.is_some_and(|t| t.elapsed() < GAME_LOBBY_EXCHANGE) {
            return;
        }
        self.game_lobby_at = Some(Instant::now());
        let repeat = session_repeat();
        match self.role {
            Role::Hosting { lobby } => {
                let id = GAME_LOBBY_TO_PUBLISH.load(Ordering::Relaxed);
                if repeat {
                    // The id is withdrawn ("0") when the game session ended, so a guest never joins a dead lobby.
                    if let Some(text) = game_lobby_publish(id, self.game_lobby_last) {
                        let ok = set_lobby_data(&self.mm, lobby, LOBBY_KEY_GAME, &text);
                        if id == 0 {
                            log::info!("coop: withdrew the game's session lobby (usc_game=0) (ok={ok})");
                        } else {
                            log::info!("coop: published the game's session lobby on our lobby ({LOBBY_KEY_GAME}, ok={ok})");
                        }
                        if ok {
                            self.game_lobby_last = id;
                        }
                    }
                } else if id != 0 && id != self.game_lobby_last {
                    let ok = set_lobby_data(&self.mm, lobby, LOBBY_KEY_GAME, &format!("{id:x}"));
                    log::info!("coop: published the game's session lobby on our lobby ({LOBBY_KEY_GAME}, ok={ok})");
                    if ok {
                        self.game_lobby_last = id;
                    }
                }
                let resets = WORLD_RESETS_TO_PUBLISH.load(Ordering::Relaxed);
                if resets != self.resets_last && set_lobby_data(&self.mm, lobby, LOBBY_KEY_RESET, &resets.to_string()) {
                    self.resets_last = resets;
                }
                let reopens = REOPENS.load(Ordering::Relaxed);
                if (reopens != REOPEN_PUBLISHED.load(Ordering::Relaxed) || REOPEN_LOBBY.load(Ordering::Relaxed) != lobby)
                    && set_lobby_data(&self.mm, lobby, LOBBY_KEY_REOPEN, &reopens.to_string())
                {
                    REOPEN_PUBLISHED.store(reopens, Ordering::Relaxed);
                    REOPEN_LOBBY.store(lobby, Ordering::Relaxed);
                    if reopens != 0 {
                        log::info!("coop: published the host's world reopen count ({LOBBY_KEY_REOPEN}={reopens})");
                    }
                }
                // Each guest's rest count (member data), summed.
                if let Ok(key) = CString::new(MEMBER_KEY_REST) {
                    // SAFETY: resolved flat methods on our own lobby; strings copied out at once.
                    let n = unsafe { (self.mm.get_num_members)(self.mm.iface, lobby) };
                    let mut total = 0u32;
                    let mut seen = false;
                    for i in 0..n.max(0) {
                        let user = unsafe { (self.mm.get_member_by_index)(self.mm.iface, lobby, i) };
                        if user == self.self_id {
                            continue;
                        }
                        let p = unsafe { (self.mm.get_member_data)(self.mm.iface, lobby, user, key.as_ptr()) };
                        if !p.is_null() {
                            let text = unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy();
                            if let Ok(v) = text.trim().parse::<u32>() {
                                total = total.wrapping_add(v);
                                seen = true;
                            }
                        }
                    }
                    if seen {
                        GUEST_RESTS_FROM_GUESTS.store(total, Ordering::Relaxed);
                    } else if repeat {
                        // No guest's count on the lobby: "none read", so the next guest's first count is a
                        // baseline again (solo_rules `rests_step`).
                        GUEST_RESTS_FROM_GUESTS.store(u32::MAX, Ordering::Relaxed);
                    }
                }
                // Each guest's "pass time" request (member data): a changed text is a new request.
                if let Ok(key) = CString::new(MEMBER_KEY_TIME) {
                    // SAFETY: resolved flat methods on our own lobby; strings copied out at once.
                    let n = unsafe { (self.mm.get_num_members)(self.mm.iface, lobby) };
                    for i in 0..n.max(0) {
                        let user = unsafe { (self.mm.get_member_by_index)(self.mm.iface, lobby, i) };
                        if user == self.self_id {
                            continue;
                        }
                        let p = unsafe { (self.mm.get_member_data)(self.mm.iface, lobby, user, key.as_ptr()) };
                        if p.is_null() {
                            continue;
                        }
                        let text = unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned();
                        if text.is_empty() {
                            continue;
                        }
                        let Ok(mut seen) = PASS_TIME_SEEN.lock() else { continue };
                        let map = seen.get_or_insert_with(Default::default);
                        if map.get(&user) == Some(&text) {
                            continue;
                        }
                        map.insert(user, text.clone());
                        drop(seen);
                        if let Some(t) = parse_pass_time(&text)
                            && let Ok(mut q) = PASS_TIME_FROM_GUESTS.lock()
                        {
                            log::info!("coop: a guest asked to pass the time to {:02}:{:02}:{:02} ({MEMBER_KEY_TIME})", t.0, t.1, t.2);
                            q.push((peer_tag(user), t));
                        }
                    }
                }
                let dest = HOST_DEST_TO_PUBLISH.lock().ok().and_then(|d| d.clone());
                if repeat
                    && dest.is_none()
                    && !self.dest_last.is_empty()
                    && set_lobby_data(&self.mm, lobby, LOBBY_KEY_DEST, "")
                {
                    // The game session ended: the place goes with it.
                    self.dest_last.clear();
                }
                if let Some(dest) = dest
                    && dest != self.dest_last
                {
                    let ok = set_lobby_data(&self.mm, lobby, LOBBY_KEY_DEST, &dest);
                    if self.dest_last.is_empty() {
                        log::info!("coop: published the host player's place on our lobby ({LOBBY_KEY_DEST}={dest}, ok={ok})");
                    }
                    if ok {
                        self.dest_last = dest;
                    }
                }
            }
            Role::Joined { lobby } if repeat => {
                let rests = GUEST_RESTS_TO_PUBLISH.load(Ordering::Relaxed);
                if rests != self.rests_last
                    && let (Ok(k), Ok(v)) = (CString::new(MEMBER_KEY_REST), CString::new(rests.to_string()))
                {
                    // SAFETY: resolved flat method on our own lobby; strings outlive the call.
                    unsafe { (self.mm.set_member_data)(self.mm.iface, lobby, k.as_ptr(), v.as_ptr()) };
                    self.rests_last = rests;
                }
                let want = PASS_TIME_TO_PUBLISH.lock().ok().and_then(|t| t.clone());
                if let Some(want) = want
                    && PASS_TIME_PUBLISHED.lock().is_ok_and(|last| *last != want)
                    && let (Ok(k), Ok(v)) = (CString::new(MEMBER_KEY_TIME), CString::new(want.clone()))
                {
                    // SAFETY: resolved flat method on our own lobby; strings outlive the call.
                    unsafe { (self.mm.set_member_data)(self.mm.iface, lobby, k.as_ptr(), v.as_ptr()) };
                    log::info!("coop: published a 'pass time' request for the host ({MEMBER_KEY_TIME}={want})");
                    if let Ok(mut last) = PASS_TIME_PUBLISHED.lock() {
                        *last = want;
                    }
                }
                // What the host published, read whole on every exchange and stored with this driver's generation
                // ([`FROM_HOST`]): an unset or withdrawn value reads as "none", not as the last one seen.
                let read = |name: &str| -> String {
                    let Ok(key) = CString::new(name) else { return String::new() };
                    // SAFETY: resolved flat method; `key` outlives the call. Steam returns a pointer to its own
                    // NUL-terminated copy ("" when unset), valid until the next call: copied out at once.
                    let p = unsafe { (self.mm.get_lobby_data)(self.mm.iface, lobby, key.as_ptr()) };
                    if p.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().trim().to_string() }
                };
                let resets = read(LOBBY_KEY_RESET).parse::<u32>().unwrap_or(u32::MAX);
                REOPEN_FROM_HOST.store(read(LOBBY_KEY_REOPEN).parse::<u32>().unwrap_or(u32::MAX), Ordering::Relaxed);
                let dest = Some(read(LOBBY_KEY_DEST)).filter(|t| !t.is_empty());
                let id = u64::from_str_radix(&read(LOBBY_KEY_GAME), 16).unwrap_or(0);
                if let Some(text) = &dest
                    && !self.dest_logged
                {
                    self.dest_logged = true;
                    log::info!("coop: read the host player's place off our lobby ({LOBBY_KEY_DEST}={text})");
                }
                if id != self.game_lobby_last {
                    if id != 0 {
                        log::info!("coop: read the host game's session lobby off our lobby ({LOBBY_KEY_GAME})");
                    } else {
                        log::info!("coop: the host has no game session right now (usc_game=0)");
                    }
                    self.game_lobby_last = id;
                }
                *FROM_HOST.lock().unwrap_or_else(|e| e.into_inner()) = (self.generation, id, dest, resets);
            }
            Role::Joined { lobby } => {
                let rests = GUEST_RESTS_TO_PUBLISH.load(Ordering::Relaxed);
                if rests != self.rests_last
                    && let (Ok(k), Ok(v)) = (CString::new(MEMBER_KEY_REST), CString::new(rests.to_string()))
                {
                    // SAFETY: resolved flat method on our own lobby; strings outlive the call.
                    unsafe { (self.mm.set_member_data)(self.mm.iface, lobby, k.as_ptr(), v.as_ptr()) };
                    self.rests_last = rests;
                }
                let want = PASS_TIME_TO_PUBLISH.lock().ok().and_then(|t| t.clone());
                if let Some(want) = want
                    && PASS_TIME_PUBLISHED.lock().is_ok_and(|last| *last != want)
                    && let (Ok(k), Ok(v)) = (CString::new(MEMBER_KEY_TIME), CString::new(want.clone()))
                {
                    // SAFETY: resolved flat method on our own lobby; strings outlive the call.
                    unsafe { (self.mm.set_member_data)(self.mm.iface, lobby, k.as_ptr(), v.as_ptr()) };
                    log::info!("coop: published a 'pass time' request for the host ({MEMBER_KEY_TIME}={want})");
                    if let Ok(mut last) = PASS_TIME_PUBLISHED.lock() {
                        *last = want;
                    }
                }
                if let Ok(key) = CString::new(LOBBY_KEY_RESET) {
                    // SAFETY: as for `usc_game` below.
                    let p = unsafe { (self.mm.get_lobby_data)(self.mm.iface, lobby, key.as_ptr()) };
                    if !p.is_null() {
                        let text = unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy();
                        if let Ok(v) = text.trim().parse::<u32>() {
                            WORLD_RESETS_FROM_HOST.store(v, Ordering::Relaxed);
                        }
                    }
                }
                if let Ok(key) = CString::new(LOBBY_KEY_DEST) {
                    // SAFETY: as for `usc_game` below; the text is copied out at once.
                    let p = unsafe { (self.mm.get_lobby_data)(self.mm.iface, lobby, key.as_ptr()) };
                    if !p.is_null() {
                        let text = unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().trim().to_string();
                        if !text.is_empty() && text != self.dest_last {
                            if self.dest_last.is_empty() {
                                log::info!("coop: read the host player's place off our lobby ({LOBBY_KEY_DEST}={text})");
                            }
                            self.dest_last = text.clone();
                            if let Ok(mut d) = HOST_DEST_FROM_HOST.lock() {
                                *d = Some(text);
                            }
                        }
                    }
                }
                let Ok(key) = CString::new(LOBBY_KEY_GAME) else { return };
                // SAFETY: resolved flat method; `key` outlives the call. Steam returns a pointer to its
                // own NUL-terminated copy ("" when unset), valid until the next call — read it now.
                let p = unsafe { (self.mm.get_lobby_data)(self.mm.iface, lobby, key.as_ptr()) };
                if p.is_null() {
                    return;
                }
                let text = unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy();
                let id = u64::from_str_radix(text.trim(), 16).unwrap_or(0);
                if id != 0 && id != self.game_lobby_last {
                    self.game_lobby_last = id;
                    GAME_LOBBY_FROM_HOST.store(id, Ordering::Relaxed);
                    log::info!("coop: read the host game's session lobby off our lobby ({LOBBY_KEY_GAME})");
                }
            }
            _ => {}
        }
    }

    /// Leave whatever lobby we currently hold, if any. Invoked from [`Drop`] so session teardown — on
    /// *any* driver-thread exit path (Leave, timeout, failure, or a panic unwinding the thread) — drops
    /// the host's lobby / removes the joiner from it, with no call site able to forget. A no-op before a
    /// lobby exists at all (`HostChecking`/`JoinSeeking`).
    ///
    /// The `Creating` window is the subtle one: `CreateLobby` is an async `SteamAPICall` with no lobby
    /// id yet, so a naive teardown would leave nothing — but Steam still *finishes* creating the public
    /// lobby afterward, leaving one we own but never leave (a lobby-slot leak that lingers until Steam
    /// GCs it). (It's untagged — the `usc_pw` key is only set in [`poll_create`](Self::poll_create) on
    /// success — so a joiner's filtered list can't actually find it; still, an owned public lobby we
    /// never leave is a leak worth closing.) We close it by briefly resolving the in-flight handle and
    /// leaving its result (see [`leave_in_flight_create`](Self::leave_in_flight_create)).
    fn leave(&self) {
        // 2026-12-04: a host blanks what a joiner searches and reads before it leaves its lobby. Valve's list
        // keeps a left lobby for some seconds; with the password key empty the joiner's filter (and this
        // host's own next existence check) no longer matches it, and nobody reads a dead session's id.
        if let Role::Hosting { lobby } = self.role
            && session_repeat()
        {
            set_lobby_data(&self.mm, lobby, LOBBY_KEY_PASSWORD, "");
            set_lobby_data(&self.mm, lobby, LOBBY_KEY_GAME, "0");
            set_lobby_data(&self.mm, lobby, LOBBY_KEY_DEST, "");
        }
        match self.role {
            // `Joining`: LeaveLobby on a lobby whose `JoinLobby` hasn't fully completed is a documented
            // no-op, so leaving here is safe — we may not yet be a member, and Steam handles that.
            Role::Hosting { lobby } | Role::Joined { lobby } | Role::Joining { lobby, .. } => {
                // SAFETY: resolved flat method; us → Steam.
                unsafe { (self.mm.leave_lobby)(self.mm.iface, lobby) };
            }
            // Async create still in flight: resolve it and leave the lobby it produces (below), else
            // Steam orphans a public lobby we own with no one in it.
            Role::Creating { call } => self.leave_in_flight_create(call),
            Role::HostChecking | Role::JoinSeeking => {} // no lobby exists yet — nothing to leave
        }
    }

    /// Teardown while a `CreateLobby` is still in flight (`Creating { call }`): the call has no lobby id
    /// yet, but Steam will finish creating the public lobby *after* we drop, leaving one we own but never
    /// leave. [`leave`](Self::leave) runs on the exiting driver thread, so a **bounded** blocking poll is
    /// acceptable: poll the handle via [`Utils`] (the same poll-only read path as
    /// [`poll_create`](Self::poll_create) — never registering a call-result, per the module's
    /// poll-not-pump rule) for up to [`CREATE_TEARDOWN_POLLS`] short steps and leave the resulting lobby.
    /// If it doesn't resolve within the budget we log and give up — a rare orphan beats hanging teardown
    /// unbounded.
    fn leave_in_flight_create(&self, call: SteamAPICall) {
        for i in 0..CREATE_TEARDOWN_POLLS {
            match self.utils.completed(call) {
                None => {} // still creating — fall through to the inter-poll sleep below
                Some(true) => return, // completed with an IO failure: no id to leave (the rare residual orphan)
                Some(false) => {
                    let mut res = LobbyCreated { result: 0, lobby: 0 };
                    if self.utils.read_result(call, CB_LOBBY_CREATED, &mut res)
                        && res.result == E_RESULT_OK
                        && res.lobby != 0
                    {
                        // SAFETY: resolved flat method; us → Steam.
                        unsafe { (self.mm.leave_lobby)(self.mm.iface, res.lobby) };
                    }
                    return; // completed (whether or not a lobby came back) — done either way
                }
            }
            // Pending — wait a beat before the next poll, but not after the final one (no re-poll follows).
            if i + 1 < CREATE_TEARDOWN_POLLS {
                std::thread::sleep(CREATE_TEARDOWN_POLL_DELAY);
            }
        }
        log::warn!(
            "steam: lobby teardown — CreateLobby still in flight after ~{}ms; a public lobby may be orphaned (rare)",
            (CREATE_TEARDOWN_POLLS - 1) as u128 * CREATE_TEARDOWN_POLL_DELAY.as_millis()
        );
    }

    /// Host: write our build token as lobby data until Steam answers true, at most once per
    /// [`BUILD_EXCHANGE`]. Called at lobby creation (next to `usc_ver`, so every joiner gets it with the
    /// first lobby data), while waiting for a guest ([`poll`](Self::poll)) and during a session
    /// ([`build_host`](Self::build_host)). A failing write is logged on its 1st and 10th try, not every second.
    fn host_publish_build(&mut self, lobby: u64) {
        if self.build_sent || self.build_pub_at.is_some_and(|t| t.elapsed() < BUILD_EXCHANGE) {
            return;
        }
        self.build_pub_at = Some(Instant::now());
        let token = crate::build_info::token();
        let ok = set_lobby_data(&self.mm, lobby, LOBBY_KEY_BUILD, &token);
        self.build_writes += 1;
        self.build_sent = ok;
        if ok || self.build_writes == 1 || self.build_writes == 10 {
            log::info!("coop: published our build on our lobby ({LOBBY_KEY_BUILD}={token}, ok={ok})");
        }
    }

    /// Start a session from a clean reading of the partner's build: a host keeps its lobby (and this value)
    /// across guests, and a reading of the last guest must not be judged against the next one. What we
    /// published stays (the lobby still holds our token).
    pub fn forget_partner_build(&mut self) {
        self.partner_build = Partner::Unknown;
        self.build_absent = 0;
        self.build_blank = 0;
        self.build_changes = 0;
    }

    /// Exchange the build tokens over our lobby, at most once per [`BUILD_EXCHANGE`]: publish ours until it is
    /// confirmed, read the partner's, log a change. Its own function and timer, apart from
    /// [`exchange_game_lobby`](Self::exchange_game_lobby), so nothing there can skip it. Called from the
    /// session loop, linked or not: two builds that cannot talk over the side channel still read each other
    /// here.
    pub fn exchange_build(&mut self) {
        if self.build_at.is_some_and(|t| t.elapsed() < BUILD_EXCHANGE) {
            return;
        }
        self.build_at = Some(Instant::now());
        match self.role {
            Role::Hosting { lobby } => self.build_host(lobby),
            Role::Joined { lobby } => self.build_guest(lobby),
            _ => {}
        }
    }

    /// Host: (re)publish our token, then read the partner's off its member data. The control key is the rest
    /// count every guest publishes over the same path (`usc_rest`).
    fn build_host(&mut self, lobby: u64) {
        self.host_publish_build(lobby);
        // SAFETY: resolved flat methods on our own lobby; `iface` read-only.
        let count = unsafe { (self.mm.get_num_members)(self.mm.iface, lobby) };
        let member = (0..count.max(0))
            .map(|i| unsafe { (self.mm.get_member_by_index)(self.mm.iface, lobby, i) })
            .find(|m| *m != 0 && *m != self.self_id);
        match member {
            None => self.judge_partner(false, "", false, MEMBER_KEY_REST),
            Some(member) => {
                let token = member_text(&self.mm, lobby, member, MEMBER_KEY_BUILD);
                let control = !member_text(&self.mm, lobby, member, MEMBER_KEY_REST).is_empty();
                self.judge_partner(true, &token, control, MEMBER_KEY_REST);
            }
        }
    }

    /// Guest: write our token as member data until it reads back (`SetLobbyMemberData` answers nothing): on
    /// each of the first 10 ticks, then every 30 s. Then read the host's off the lobby data; the control key
    /// is `usc_ver`, which every host writes when it creates its lobby.
    fn build_guest(&mut self, lobby: u64) {
        if !self.build_sent {
            let token = crate::build_info::token();
            let mut confirmed = member_text(&self.mm, lobby, self.self_id, MEMBER_KEY_BUILD) == token;
            if !confirmed
                && (self.build_ticks < 10 || self.build_ticks.is_multiple_of(30))
                && let (Ok(k), Ok(v)) = (CString::new(MEMBER_KEY_BUILD), CString::new(token.clone()))
            {
                // SAFETY: resolved flat method on our own lobby; strings outlive the call.
                unsafe { (self.mm.set_member_data)(self.mm.iface, lobby, k.as_ptr(), v.as_ptr()) };
                self.build_writes += 1;
                confirmed = member_text(&self.mm, lobby, self.self_id, MEMBER_KEY_BUILD) == token;
            }
            if confirmed {
                self.build_sent = true;
                log::info!(
                    "coop: published our build as member data ({MEMBER_KEY_BUILD}={token}, read back after {} write(s))",
                    self.build_writes
                );
            } else {
                self.build_ticks += 1;
                if self.build_ticks == 10 {
                    log::warn!("coop: our build does not read back from the lobby after 10 writes ({MEMBER_KEY_BUILD})");
                }
            }
        }
        let token = lobby_text(&self.mm, lobby, LOBBY_KEY_BUILD);
        let control = !lobby_text(&self.mm, lobby, LOBBY_KEY_VERSION).is_empty();
        self.judge_partner(true, &token, control, LOBBY_KEY_VERSION);
    }

    /// One reading of the partner's build: log a change, nothing else (the session loop compares
    /// [`partner_build`](Self::partner_build) and judges). "An older build" is decided only with the control
    /// key present ([`build_check::observe`]); a partner with neither token nor control key stays unknown.
    /// The value is the other PC's to set, once a second: a reading that keeps changing is followed
    /// [`build_check::CHANGES_MAX`] times in a session and then left as it is, so neither the log nor the
    /// notices that follow from a change can be driven from there.
    fn judge_partner(&mut self, present: bool, token: &str, control: bool, control_key: &'static str) {
        if present && token.is_empty() && !control {
            self.build_blank += 1;
            if self.build_blank == 10 {
                log::info!(
                    "coop: the partner's build is still unknown after 10 readings (no {LOBBY_KEY_BUILD} and no {control_key} from it)"
                );
            }
        } else {
            self.build_blank = 0;
        }
        let now = build_check::observe(&mut self.build_absent, present, token, control);
        if now == self.partner_build {
            return;
        }
        let change = build_check::count_change(&mut self.build_changes);
        if change == build_check::Change::Dropped {
            return;
        }
        match &now {
            Partner::Token(token) => log::info!("coop: read the partner's build ({LOBBY_KEY_BUILD}={token})"),
            Partner::Older => log::info!(
                "coop: the partner publishes no build ({LOBBY_KEY_BUILD} empty for {} readings, {control_key} present): an older build",
                build_check::OLDER_AFTER
            ),
            Partner::Unknown => {
                log::info!("coop: the partner's build is unknown (no partner in the lobby, or its lobby data has not arrived)")
            }
        }
        self.partner_build = now;
        if change == build_check::Change::Last {
            log::warn!(
                "coop: the partner's build reading changed {} times in this session; it is not followed any further ({LOBBY_KEY_BUILD})",
                build_check::CHANGES_MAX
            );
        }
    }

    /// The last reading of the partner's build ([`exchange_build`](Self::exchange_build)).
    pub fn partner_build(&self) -> &Partner {
        &self.partner_build
    }

    /// Poll the flow one tick, returning the current [`LobbyResult`]. Called each tick by the co-op
    /// driver until it yields a terminal result (`Resolved`/`Failed`).
    pub fn poll(&mut self) -> LobbyResult {
        // Service any outstanding filtered-list result first — it drives the create-vs-fail (host) or
        // join (joiner) decision and can yield a terminal failure (a host finding an existing lobby).
        if let Some(result) = self.service_list() {
            return result;
        }

        match self.role {
            Role::HostChecking => {
                // Issue the single existence-check list on the retry cadence until it returns.
                self.maybe_request_list();
                LobbyResult::Pending
            }
            Role::Creating { call } => self.poll_create(call),
            Role::Hosting { lobby } => {
                // Our build token, until Steam took it (a write only while the first one has not succeeded, at most
                // one a second): on the lobby before a guest can read `usc_ver` without it.
                self.host_publish_build(lobby);
                match self.poll_host_members(lobby) {
                    Some((peer, is_host)) => LobbyResult::Resolved { peer, is_host },
                    None => LobbyResult::Hosting,
                }
            }
            Role::JoinSeeking => {
                self.maybe_request_list();
                LobbyResult::Pending
            }
            Role::Joining { call, lobby } => self.poll_join(call, lobby),
            Role::Joined { lobby } => match self.poll_owner(lobby) {
                Some((peer, is_host)) => LobbyResult::Resolved { peer, is_host },
                None => LobbyResult::Pending,
            },
        }
    }

    /// Poll a pending `RequestLobbyList`; on completion, act on the match count per our role. Returns
    /// `Some(Failed)` only when a host's existence check finds a lobby (terminal); otherwise `None`
    /// (state may have advanced to `Creating`/`Joining`).
    fn service_list(&mut self) -> Option<LobbyResult> {
        let call = self.list_call?;
        match self.utils.completed(call) {
            None => None,                                     // still pending
            Some(true) => {
                self.list_call = None; // IO failure — drop it; the cadence re-issues
                None
            }
            Some(false) => {
                self.list_call = None;
                let mut res = LobbyMatchList { matching: 0 };
                if self.utils.read_result(call, CB_LOBBY_MATCH_LIST, &mut res) {
                    self.handle_list(res.matching)
                } else {
                    None
                }
            }
        }
    }

    /// Act on a returned filtered list per the role we're playing. Collects the matching **lobby
    /// SteamIDs** (the only key readable pre-join), then: `HostChecking` ⇒ any match means a lobby
    /// already exists (terminal failure, "Join instead"), none ⇒ create ours; `JoinSeeking` ⇒ join the
    /// lowest-id match if any, else keep seeking. Returns `Some(Failed)` only for the host-exists case.
    fn handle_list(&mut self, matching: u32) -> Option<LobbyResult> {
        crate::coop::note_lobby_list(matching);
        // Lobby SteamIDs of each match. `get_by_index` indexes the *last* list (the one we just
        // completed) and returns the id pre-join; the owner/members are NOT readable until we join.
        let mut lobbies: Vec<u64> = Vec::new();
        for i in 0..matching as i32 {
            // SAFETY: resolved flat method; `iface` read-only; `i` in range (i < matching).
            let lobby = unsafe { (self.mm.get_by_index)(self.mm.iface, i) };
            if lobby != 0 {
                lobbies.push(lobby);
            }
        }

        match self.role {
            Role::HostChecking => {
                if lobbies.is_empty() {
                    // No one is hosting on this password — create our own and become the host.
                    self.host_match_since = None;
                    self.start_create();
                    None
                } else if session_repeat()
                    && host_exists_verdict(
                        *self.host_match_since.get_or_insert_with(Instant::now),
                        Instant::now(),
                        crate::solo_rules::live_rejoin_retry() && crate::coop::lobby_lost_within(OWN_LOBBY_LOST_RECENT),
                    ) == HostExists::Wait
                {
                    // Most likely our own lobby of a moment ago, still on Valve's list: list again on the 2 s
                    // pace (the role stays `HostChecking`) before telling the user to Join instead.
                    if !self.host_match_logged {
                        self.host_match_logged = true;
                        log::info!("coop: a lobby with this password is still listed; checking again");
                    }
                    None
                } else {
                    // A friend already opened a world on this password; tell the user to Join instead.
                    let why = "A world with this password is already open. Use Join world instead.";
                    crate::coop::note_lobby_failure(why);
                    Some(LobbyResult::Failed(why.to_string()))
                }
            }
            Role::JoinSeeking => {
                // Existing lobby ⇒ join the lowest-id one (deterministic if several match); none ⇒ keep
                // listing on the cadence until one appears or the driver's join timeout fires.
                if let Some(lobby) = lobbies.iter().copied().min() {
                    self.listed_once = true;
                    self.start_join(lobby);
                }
                None
            }
            // A stray list result while a create/join is in flight or already joined — ignore it.
            _ => None,
        }
    }

    /// Poll our in-flight `CreateLobby`. On success, publish the password/version data and become the
    /// host (`Hosting`); a create failure is terminal (a host can't proceed without its lobby).
    fn poll_create(&mut self, call: SteamAPICall) -> LobbyResult {
        match self.utils.completed(call) {
            None => LobbyResult::Pending,
            Some(true) => {
                let why = "Couldn't open the world (Steam reported an IO failure creating the lobby).";
                crate::coop::note_lobby_failure(why);
                LobbyResult::Failed(why.to_string())
            }
            Some(false) => {
                let mut res = LobbyCreated { result: 0, lobby: 0 };
                if self.utils.read_result(call, CB_LOBBY_CREATED, &mut res)
                    && res.result == E_RESULT_OK
                {
                    set_lobby_data(&self.mm, res.lobby, LOBBY_KEY_PASSWORD, &self.key);
                    set_lobby_data(&self.mm, res.lobby, LOBBY_KEY_VERSION, &PROTOCOL_VERSION.to_string());
                    self.host_publish_build(res.lobby);
                    crate::coop::note_lobby_created();
                    self.role = Role::Hosting { lobby: res.lobby };
                    LobbyResult::Hosting
                } else {
                    let why = format!("Couldn't open the world (CreateLobby failed, EResult {}).", res.result);
                    crate::coop::note_lobby_failure(why.clone());
                    LobbyResult::Failed(why)
                }
            }
        }
    }

    /// Poll our in-flight `JoinLobby`. On success, move to `Joined` (the owner read is deferred to
    /// [`poll_owner`], to tolerate owner metadata lagging the enter); a join failure drops back to
    /// `JoinSeeking` so the cadence retries (the host's lobby may still be coming up) until the driver's
    /// join timeout fires. Always returns `Pending` — joining is never terminal here.
    fn poll_join(&mut self, call: SteamAPICall, lobby: u64) -> LobbyResult {
        match self.utils.completed(call) {
            None => {} // pending
            Some(true) => {
                crate::coop::note_lobby_failure("JoinLobby reported an IO failure");
                self.role = Role::JoinSeeking;
            }
            Some(false) => {
                let mut res =
                    LobbyEnter { lobby: 0, chat_permissions: 0, locked: 0, enter_response: 0 };
                if !self.utils.read_result(call, CB_LOBBY_ENTER, &mut res) {
                    crate::coop::note_lobby_failure("JoinLobby failed");
                    self.role = Role::JoinSeeking;
                } else if res.enter_response == E_CHAT_ROOM_ENTER_RESPONSE_SUCCESS {
                    crate::coop::note_lobby_joined();
                    self.role = Role::Joined { lobby };
                } else {
                    // Read succeeded but Steam reports we didn't actually enter (full / gone / not
                    // allowed). Don't sit in `Joined` waiting on an owner that will never resolve — drop
                    // back to the search so the cadence retries (or the driver's join timeout fires).
                    crate::coop::note_lobby_failure(format!(
                        "JoinLobby rejected (EChatRoomEnterResponse {})",
                        res.enter_response
                    ));
                    self.role = Role::JoinSeeking;
                }
            }
        }
        LobbyResult::Pending
    }

    /// Host: scan our lobby's members for the non-self entry — that's the joiner, our rung-2 peer. A member skipped
    /// after its link ended ([`skip_peer`](Self::skip_peer)) is passed over until it was seen gone or 30 s passed.
    fn poll_host_members(&mut self, lobby: u64) -> Option<(u64, bool)> {
        // SAFETY: resolved flat methods; `iface` read-only.
        let count = unsafe { (self.mm.get_num_members)(self.mm.iface, lobby) };
        let members: Vec<u64> =
            (0..count.max(0)).map(|i| unsafe { (self.mm.get_member_by_index)(self.mm.iface, lobby, i) }).collect();
        if let Some(skip) = self.skip {
            match host_skip(&skip, members.contains(&skip.peer), Instant::now()) {
                SkipVerdict::Skip => {}
                SkipVerdict::SeenGone => {
                    self.skip = None;
                    if crate::door_watch::take_line(&SKIP_GONE_LINES, SKIP_LINES_MAX, "coop: a skipped member seen gone") {
                        log::info!(
                            "coop: skipping {} in our lobby until it is seen gone (or 30 s): seen gone after {} ms",
                            peer_tag(skip.peer),
                            skip.since.elapsed().as_millis()
                        );
                    }
                }
                SkipVerdict::TimedOut => {
                    self.skip = None;
                    if crate::door_watch::take_line(&SKIP_TIMED_OUT_LINES, SKIP_LINES_MAX, "coop: a skipped member's 30 s") {
                        log::info!("coop: skipping {} in our lobby until it is seen gone (or 30 s): 30 s passed", peer_tag(skip.peer));
                    }
                }
            }
        }
        let skipped = self.skip.map(|s| s.peer);
        for member in members {
            if member != 0 && member != self.self_id && Some(member) != skipped {
                // We are the host, so the host id (ours) is trivially known; stamp it resolved now that
                // the joiner (`member`, the non-self entry) has appeared — that's our rung-2 peer.
                crate::coop::note_lobby_host_resolved();
                return Some((member, true));
            }
        }
        None
    }

    /// Joiner: resolve the host from `GetLobbyOwner`. Owner metadata can lag `LobbyEnter`, so a transient
    /// `0` means "poll again", not failure.
    fn poll_owner(&self, lobby: u64) -> Option<(u64, bool)> {
        // SAFETY: resolved flat method; `iface` read-only.
        let owner = unsafe { (self.mm.get_lobby_owner)(self.mm.iface, lobby) };
        if owner != 0 {
            crate::coop::note_lobby_host_resolved();
            Some((owner, false))
        } else {
            None
        }
    }

    /// Issue `CreateLobby` and enter the `Creating` state. A refused call leaves us in `HostChecking`,
    /// where the retry cadence re-lists and tries to create again (the driver's setup timeout bounds it).
    fn start_create(&mut self) {
        crate::coop::note_lobby_role(LobbyRole::Host);
        // SAFETY: resolved flat method; us → Steam.
        let call =
            unsafe { (self.mm.create_lobby)(self.mm.iface, ELOBBY_TYPE_PUBLIC, LOBBY_MAX_MEMBERS) };
        if call == API_CALL_INVALID {
            crate::coop::note_lobby_failure("CreateLobby returned no API call (Steam refused it)");
            return; // stay in HostChecking; the retry cadence tries again
        }
        self.role = Role::Creating { call };
    }

    /// Issue `JoinLobby` for `lobby` and enter the `Joining` state. A refused call drops back to
    /// `JoinSeeking` so the cadence retries.
    fn start_join(&mut self, lobby: u64) {
        crate::coop::note_lobby_role(LobbyRole::Joiner);
        // SAFETY: resolved flat method; us → Steam.
        let call = unsafe { (self.mm.join_lobby)(self.mm.iface, lobby) };
        if call == API_CALL_INVALID {
            crate::coop::note_lobby_failure("JoinLobby returned no API call (Steam refused it)");
            self.role = Role::JoinSeeking;
            return;
        }
        self.role = Role::Joining { call, lobby };
    }

    /// (Re)issue a filtered `RequestLobbyList` on the [`LOBBY_LIST_RETRY`] cadence, unless one is already
    /// in flight. The string filter is consumed per request, so re-apply it every time.
    fn maybe_request_list(&mut self) {
        if self.list_call.is_some() {
            return; // one already outstanding
        }
        if self.last_request.is_some_and(|t| t.elapsed() < LOBBY_LIST_RETRY) {
            return; // too soon since the last request
        }
        let (Ok(fk), Ok(fv)) = (CString::new(LOBBY_KEY_PASSWORD), CString::new(self.key.clone()))
        else {
            crate::coop::note_lobby_failure("could not marshal the lobby password filter");
            return;
        };
        self.last_request = Some(Instant::now());
        // SAFETY: resolved flat methods; the CStrings outlive the calls.
        unsafe { (self.mm.add_filter)(self.mm.iface, fk.as_ptr(), fv.as_ptr(), ELOBBY_CMP_EQUAL) };
        let call = unsafe { (self.mm.request_list)(self.mm.iface) };
        if call != API_CALL_INVALID {
            self.list_call = Some(call);
        }
        // A refused request leaves `list_call` None; the next cadence tick retries.
    }
}

/// Whether the lobby actions' Steam interfaces (`ISteamMatchmaking` + `ISteamUtils`) resolve right
/// now — the exact binding [`LobbyDiscovery::start`] needs beyond rung-1 identity and rung-2
/// networking. The readiness probe ([`crate::steam_ready`]) requires this too, so Open/Join aren't
/// enabled while an interface the lobby flow depends on is still absent (otherwise the player could
/// trigger Open/Join only to have discovery degrade immediately). Resolves and immediately drops the
/// transient interfaces — purely a readiness check, like [`Networking::resolve`] in the probe.
pub fn lobby_interfaces_available() -> bool {
    // SAFETY: borrow the already-loaded module handle (same as rung 1/2/4); not-found means Steam
    // hasn't loaded yet, so the interfaces aren't available.
    let module = match unsafe { GetModuleHandleA(s!("steam_api64.dll")) } {
        Ok(m) => m,
        Err(_) => return false,
    };
    Matchmaking::resolve(module).is_some() && Utils::resolve(module).is_some()
}

/// **Rung-4 lobby probe** (the re-derivation tool) — gated by `[debug.probes] lobby_callback_probe`
/// (off by default), wired in [`crate::app`]. Confirms the mechanism the real discovery
/// ([`LobbyDiscovery`]) is built on: that an in-process `CreateLobby` succeeds and its `SteamAPICall_t`
/// resolves cleanly when **polled** via `ISteamUtils` (`IsAPICallCompleted`/`GetAPICallResult`).
///
/// This settled the rung-4 design question: ELDEN
/// RING pumps Steam via `RunCallbacks` and consumes a handle before we could poll it *if* we also
/// register a call-result on it — so registering is the trap and poll-only is the path. Kept as the
/// fast re-derive after a game/Steam update: it issues one harmless private `CreateLobby` and logs
/// (info, `lobby-probe:` prefix) the polled outcome. Deliberately isolated from discovery — no password,
/// no join — so a negative (the call never completes) reads just as clearly. Solo.
///
/// Re-derive after a game/Steam update: docs/COOP-CONNECTION.md rung-4 build order, step 1.
pub fn run_lobby_callback_probe() {
    // Off the loader path, after a short settle so Steam matchmaking is up (rung 1 resolves the
    // SteamID ~0.5s after load; matchmaking is ready well before this fires).
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(5));
        issue_probe_create_lobby();
    });
}

/// Body of [`run_lobby_callback_probe`], on its own thread. Resolves the binding, then retries
/// `CreateLobby` over ~a minute — polling each attempt via `ISteamUtils` (never registering a
/// call-result on the handle) — logging whether the call succeeds or IO-fails.
fn issue_probe_create_lobby() {
    // SAFETY: borrow the already-loaded module handle (same as rung 1/2); not-found = Steam not up.
    let module = match unsafe { GetModuleHandleA(s!("steam_api64.dll")) } {
        Ok(m) => m,
        Err(e) => {
            log::warn!("lobby-probe: steam_api64.dll not loaded ({e}); cannot probe");
            return;
        }
    };
    let Some(mm) = Matchmaking::resolve(module) else {
        log::warn!("lobby-probe: ISteamMatchmaking unavailable (Steam not initialized?); cannot probe");
        return;
    };

    let Some(utils) = Utils::resolve(module) else {
        log::warn!("lobby-probe: ISteamUtils poll unavailable; cannot run the retry/poll probe");
        return;
    };

    // Is THIS game session actually logged on to Steam's backend? Matchmaking (CreateLobby) needs it, but
    // identity resolves from cache even when it isn't — so a `false` here would directly explain the IO
    // failures (our offline/non-EAC launch may not bring up the Steam logon ER would for online play).
    if let Some((user_acc, _v)) = resolve_user_accessor(module) {
        // SAFETY: resolved accessor, no args; null = Steam not up.
        let user = unsafe { user_acc() };
        if !user.is_null()
            && let Some(addr) = resolve_required(module, "SteamAPI_ISteamUser_BLoggedOn", s!("SteamAPI_ISteamUser_BLoggedOn"))
        {
            type BLoggedOnFn = unsafe extern "C" fn(*mut c_void) -> bool;
            // SAFETY: documented flat-API signature declared on its fn type.
            let blogged_on: BLoggedOnFn = unsafe { std::mem::transmute::<usize, BLoggedOnFn>(addr) };
            let on = unsafe { blogged_on(user) };
            log::info!("lobby-probe: ISteamUser::BLoggedOn = {on} (is this game session connected to Steam's backend?)");
        }
    }

    // Retry CreateLobby over ~a minute, POLLING each attempt via ISteamUtils — and crucially NOT
    // registering a call-result on the handle. Registering lets ER's RunCallbacks consume/dispatch the
    // result first, so our poll then sees an expired handle (that was the earlier "InvalidHandle" IO
    // failures — an artifact, not a real CreateLobby failure). A public 2-seat lobby matches the proven
    // path (the harness on appid 480 and the real discovery code use public). A success here means
    // CreateLobby works and a poll-based rung 4 (no RegisterCallResult) is the path.
    const ATTEMPTS: u32 = 6;
    for attempt in 1..=ATTEMPTS {
        // SAFETY: resolved flat method; us → Steam.
        let call = unsafe { (mm.create_lobby)(mm.iface, ELOBBY_TYPE_PUBLIC, LOBBY_MAX_MEMBERS) };
        if call == API_CALL_INVALID {
            log::warn!("lobby-probe: attempt {attempt}/{ATTEMPTS}: CreateLobby returned no API call (Steam refused it)");
            std::thread::sleep(Duration::from_secs(8));
            continue;
        }

        // Poll this attempt's handle to completion (up to ~8s) — no call-result registered on it.
        let mut completed = false;
        let mut failed = false;
        for _ in 0..16 {
            std::thread::sleep(Duration::from_millis(500));
            let mut f = false;
            // SAFETY: resolved flat method; `iface` from the accessor; `f` is a valid out-param.
            if unsafe { (utils.is_completed)(utils.iface, call, &mut f) } {
                completed = true;
                failed = f;
                break;
            }
        }
        if completed && !failed {
            let mut buf = LobbyCreated { result: 0, lobby: 0 };
            let mut gf = false;
            // SAFETY: 16-byte LobbyCreated buffer matching CB_LOBBY_CREATED's expected size/id.
            let ok = unsafe {
                (utils.get_result)(utils.iface, call, (&mut buf as *mut LobbyCreated).cast(), size_of::<LobbyCreated>() as i32, CB_LOBBY_CREATED, &mut gf)
            };
            log::info!(
                "lobby-probe: VERDICT — CreateLobby SUCCEEDED on attempt {attempt}/{ATTEMPTS} (ok={ok} EResult={} lobby={}). The earlier IO failures were the register+poll conflict (RunCallbacks consumed the handle first), NOT a real failure. A POLL-BASED rung 4 (IsAPICallCompleted/GetAPICallResult, no RegisterCallResult) is the path.",
                buf.result,
                if buf.lobby != 0 { "set" } else { "0" }
            );
            return;
        }
        // SAFETY: resolved flat method; querying the just-completed call's failure reason.
        let reason = unsafe { (utils.get_failure_reason)(utils.iface, call) };
        log::warn!("lobby-probe: attempt {attempt}/{ATTEMPTS}: completed={completed} failed={failed} reason={reason} ({}) — retrying in 8s…", failure_reason_str(reason));
        std::thread::sleep(Duration::from_secs(8));
    }
    log::warn!("lobby-probe: VERDICT — CreateLobby IO-failed on all {ATTEMPTS} attempts over ~a minute while Steam is online and running ELDEN RING → not a timing issue. Our in-process CreateLobby is being rejected; next: compare how ERSC issues it (lobby type/params, Steam user/pipe context, whether a SteamAPI re-init / RunCallbacks priming is needed)");
}

// --- ISteamUtils manual call-result poll (the poll path rung 4 + the probe are built on) ---
type UtilsAccessor = unsafe extern "C" fn() -> *mut c_void;
type IsAPICallCompletedFn = unsafe extern "C" fn(*mut c_void, SteamAPICall, *mut bool) -> bool;
type GetAPICallResultFn =
    unsafe extern "C" fn(*mut c_void, SteamAPICall, *mut c_void, i32, i32, *mut bool) -> bool;
type GetFailureReasonFn = unsafe extern "C" fn(*mut c_void, SteamAPICall) -> i32;

/// `ISteamUtils` + the manual call-result methods. Lets us POLL a `SteamAPICall_t` for completion and
/// read its result/failure without the `CCallbackBase`/`RunCallbacks` dispatch — the same poll-not-pump
/// approach rung 1/2 use for networking. Used only on a single thread (the co-op driver, or the probe's
/// own thread), so it never crosses threads and needs no `Send`/`Sync`; we hold the raw `iface` only to
/// pass it to the flat methods.
struct Utils {
    iface: *mut c_void,
    is_completed: IsAPICallCompletedFn,
    get_result: GetAPICallResultFn,
    get_failure_reason: GetFailureReasonFn,
}

impl Utils {
    /// Has `call` completed? `None` = still pending; `Some(io_failure)` = completed, with the IO-failure
    /// flag Steam reported (a `true` means the call itself failed, e.g. `InvalidHandle`/`NetworkFailure`).
    fn completed(&self, call: SteamAPICall) -> Option<bool> {
        let mut io_failure = false;
        // SAFETY: resolved flat method; `io_failure` is a valid out-param.
        let done = unsafe { (self.is_completed)(self.iface, call, &mut io_failure) };
        done.then_some(io_failure)
    }

    /// Read a completed call's result struct (POD `T`) for `callback_id` into `out`. Returns whether the
    /// read succeeded *and* the call did not IO-fail. Call only after [`completed`](Utils::completed)
    /// returns `Some(false)`.
    fn read_result<T>(&self, call: SteamAPICall, callback_id: i32, out: &mut T) -> bool {
        let mut io_failure = false;
        // SAFETY: resolved flat method; `out` is a valid `T` buffer whose size/`callback_id` match the
        // pending call's result struct (the caller pairs them — see CB_LOBBY_* and the result structs).
        let ok = unsafe {
            (self.get_result)(
                self.iface,
                call,
                (out as *mut T).cast(),
                size_of::<T>() as i32,
                callback_id,
                &mut io_failure,
            )
        };
        ok && !io_failure
    }

    fn resolve(module: HMODULE) -> Option<Utils> {
        // SAFETY: resolved accessor taking no args; null = Steam not initialized.
        let accessor: UtilsAccessor = unsafe {
            std::mem::transmute::<usize, UtilsAccessor>(resolve_required(module, "SteamAPI_SteamUtils_v010", s!("SteamAPI_SteamUtils_v010"))?)
        };
        let iface = unsafe { accessor() };
        if iface.is_null() {
            log::warn!("lobby-probe: ISteamUtils accessor returned null (Steam not initialized?)");
            return None;
        }
        // SAFETY (each transmute): documented flat-API signature declared on its fn type.
        let is_completed: IsAPICallCompletedFn = unsafe {
            std::mem::transmute::<usize, IsAPICallCompletedFn>(resolve_required(module, "SteamAPI_ISteamUtils_IsAPICallCompleted", s!("SteamAPI_ISteamUtils_IsAPICallCompleted"))?)
        };
        let get_result: GetAPICallResultFn = unsafe {
            std::mem::transmute::<usize, GetAPICallResultFn>(resolve_required(module, "SteamAPI_ISteamUtils_GetAPICallResult", s!("SteamAPI_ISteamUtils_GetAPICallResult"))?)
        };
        let get_failure_reason: GetFailureReasonFn = unsafe {
            std::mem::transmute::<usize, GetFailureReasonFn>(resolve_required(module, "SteamAPI_ISteamUtils_GetAPICallFailureReason", s!("SteamAPI_ISteamUtils_GetAPICallFailureReason"))?)
        };
        Some(Utils { iface, is_completed, get_result, get_failure_reason })
    }
}

/// `ESteamAPICallFailure` → a short name. The reason a poll-completed call reports `failed=true`.
fn failure_reason_str(reason: i32) -> &'static str {
    match reason {
        -1 => "None",
        0 => "SteamGone (Steam client shut down)",
        1 => "NetworkFailure (lost connection to Steam backend)",
        2 => "InvalidHandle (call handle expired / already consumed)",
        3 => "MismatchedCallback (expected callback id doesn't match the result)",
        _ => "unknown",
    }
}

/// `SetLobbyData(lobby, key, value)` with the strings marshaled to C. Best-effort (a non-UTF-safe key
/// can't occur here — they're our constants — and a Steam-side failure just means the joiner won't find
/// us, which surfaces as the joiner's empty-filter report).
fn set_lobby_data(mm: &Matchmaking, lobby: u64, key: &str, value: &str) -> bool {
    let (Ok(k), Ok(v)) = (CString::new(key), CString::new(value)) else {
        return false;
    };
    // SAFETY: resolved flat method; the CStrings outlive the call.
    unsafe { (mm.set_lobby_data)(mm.iface, lobby, k.as_ptr(), v.as_ptr()) }
}

/// A lobby data value as text, trimmed ("" when unset). Steam returns a pointer to its own NUL-terminated
/// copy, valid until the next call: copied out at once.
fn lobby_text(mm: &Matchmaking, lobby: u64, key: &str) -> String {
    let Ok(k) = CString::new(key) else { return String::new() };
    // SAFETY: resolved flat method; `k` outlives the call; the result is copied before any other Steam call.
    let p = unsafe { (mm.get_lobby_data)(mm.iface, lobby, k.as_ptr()) };
    if p.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().trim().to_string() }
}

/// A lobby member's data value as text, trimmed ("" when unset); as [`lobby_text`].
fn member_text(mm: &Matchmaking, lobby: u64, user: u64, key: &str) -> String {
    let Ok(k) = CString::new(key) else { return String::new() };
    // SAFETY: resolved flat method; `k` outlives the call; the result is copied before any other Steam call.
    let p = unsafe { (mm.get_member_data)(mm.iface, lobby, user, k.as_ptr()) };
    if p.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().trim().to_string() }
}

/// The lobby-discovery password token — the `usc_pw` value a host publishes and a joiner filters on.
/// This is the cross-implementation **contract** with the `harness` prototype, so it lives in
/// host-tested core ([`unseamless_core::diagnostics::lobby_discovery_token`], pinned by a known-answer
/// test the harness mirrors) rather than being re-derived here — the two must be byte-identical or
/// discovery silently fails. The password is keyed **verbatim**: we pass the raw configured bytes with
/// no trim/case-fold/normalization (a stray normalize would break agreement).
fn password_lobby_key(password: &str) -> String {
    unseamless_core::diagnostics::lobby_discovery_token(password)
}

/// Probe `SteamAPI_SteamMatchmaking_vNNN` highest-first — mirrors the rung-1/2 accessor probes.
fn resolve_matchmaking_accessor(module: HMODULE) -> Option<(MatchmakingAccessor, u32)> {
    for version in (MM_IFACE_VERSION_MIN..=MM_IFACE_VERSION_MAX).rev() {
        let name = CString::new(format!("SteamAPI_SteamMatchmaking_v{version:03}")).ok()?;
        if let Some(addr) = proc_addr(module, PCSTR(name.as_ptr() as *const u8)) {
            // SAFETY: resolved export; the accessor's ABI is the flat-API one declared on the type.
            let accessor: MatchmakingAccessor = unsafe { std::mem::transmute(addr) };
            return Some((accessor, version));
        }
    }
    None
}

/// Resolve one required export, logging which one is missing on failure (so a Steam SDK rename names the
/// culprit). Like [`resolve_method`] but with the full symbol as the label (matchmaking + register).
fn resolve_required(module: HMODULE, what: &str, name: PCSTR) -> Option<usize> {
    let addr = proc_addr(module, name);
    if addr.is_none() {
        log::warn!("steam: required export {what} not found (Steam SDK rename? re-derive with objdump)");
    }
    addr
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_lobby_publish_withdraws_with_zero() {
        // Nothing to say while nothing changed (also at the start: 0 and 0).
        assert_eq!(game_lobby_publish(0, 0), None);
        assert_eq!(game_lobby_publish(0x0186_0000_0000_1234, 0x0186_0000_0000_1234), None);
        // A new id is published in hex; the same id again is not.
        assert_eq!(game_lobby_publish(0x0186_0000_0000_1234, 0).as_deref(), Some("186000000001234"));
        // The session ended: "0" withdraws it; then the next session's id goes out.
        assert_eq!(game_lobby_publish(0, 0x0186_0000_0000_1234).as_deref(), Some("0"));
        assert_eq!(game_lobby_publish(0x0186_0000_0000_5678, 0).as_deref(), Some("186000000005678"));
    }

    #[test]
    fn from_host_is_read_only_in_its_generation() {
        let stored = (7u64, 0x0186_0000_0000_1234u64, Some("3c000000:1.0:2.0:3.0:0.00".to_string()), 4u32);
        assert_eq!(from_host_in(&stored, 7), (stored.1, stored.2.clone(), 4));
        // A newer side-channel session (a leave, or a new F9) reads nothing of the old lobby.
        assert_eq!(from_host_in(&stored, 8), (0, None, u32::MAX));
        // The start value is nobody's generation.
        assert_eq!(from_host_in(&(0, 0, None, u32::MAX), 0), (0, None, u32::MAX));
        assert_eq!(from_host_in(&(0, 5, None, 1), 0), (0, None, u32::MAX));
    }

    /// Cross review of the merged batch (`send_auto_restart`): sends ask Steam to restart a broken session (the header's
    /// value 32) on top of reliable (8); off is build 22's reliable only.
    #[test]
    fn sends_restart_a_broken_session() {
        assert_eq!(send_flags(true), 8 | 32);
        assert_eq!(send_flags(false), 8);
    }

    /// Spec 2026-12-07b/01 (rejoin probe): the connection info is the SDK's 696-byte struct with the state, the end
    /// reason and the end text where the SDK puts them (also asserted at compile time).
    #[test]
    fn conn_info_size_matches_the_sdk() {
        assert_eq!(size_of::<ConnInfo>(), 696);
        assert_eq!(std::mem::align_of::<ConnInfo>(), 8);
        assert_eq!(std::mem::offset_of!(ConnInfo, identity_remote), 0);
        assert_eq!(std::mem::offset_of!(ConnInfo, user_data), 136);
        assert_eq!(std::mem::offset_of!(ConnInfo, listen_socket), 144);
        assert_eq!(std::mem::offset_of!(ConnInfo, addr_remote), 148);
        assert_eq!(std::mem::offset_of!(ConnInfo, pop_remote), 168);
        assert_eq!(std::mem::offset_of!(ConnInfo, state), 176);
        assert_eq!(std::mem::offset_of!(ConnInfo, end_reason), 180);
        assert_eq!(std::mem::offset_of!(ConnInfo, end_debug), 184);
        assert_eq!(std::mem::offset_of!(ConnInfo, reserved), 444);
        let info = ConnInfo::zeroed();
        assert_eq!((info.state, info.end_reason, info.end_debug[0]), (0, 0, 0));
    }

    #[test]
    fn end_debug_text_stops_at_nul_and_is_scrubbed() {
        let mut raw = [0u8; 128];
        raw[..9].copy_from_slice(b"timed out");
        raw[10..14].copy_from_slice(b"junk");
        assert_eq!(end_debug_text(&raw), "timed out");
        // No NUL at all: at most 127 bytes.
        assert_eq!(end_debug_text(&[b'a'; 128]).len(), 127);
        assert_eq!(end_debug_text(&[0u8; 128]), "");
        // A Steam id in Steam's text is never printed as it is.
        let id = 0x0110_0001_0000_0001u64.to_string();
        let mut raw = [0u8; 128];
        let text = format!("peer steamid:{id} gone");
        raw[..text.len()].copy_from_slice(text.as_bytes());
        let out = end_debug_text(&raw);
        assert!(!out.contains(&id), "{out}");
        assert!(out.starts_with("peer "), "{out}");
    }

    #[test]
    fn a_listed_lobby_fails_the_host_only_after_8_s() {
        let first = Instant::now();
        assert_eq!(host_exists_verdict(first, first, false), HostExists::Wait);
        assert_eq!(host_exists_verdict(first, first + Duration::from_millis(7900), false), HostExists::Wait);
        assert_eq!(host_exists_verdict(first, first + Duration::from_secs(8), false), HostExists::Fail);
        assert_eq!(host_exists_verdict(first, first + Duration::from_secs(60), false), HostExists::Fail);
    }

    /// Spec 2026-12-07b/06 (`rejoin_retry`): a host whose own lobby was lost within 60 s waits 30 s (not 8 s) for a
    /// listed lobby to go before "already open": it is most likely its old one.
    #[test]
    fn a_listed_lobby_waits_30_s_after_our_lobby_was_lost() {
        let first = Instant::now();
        assert_eq!(host_exists_verdict(first, first + Duration::from_secs(8), true), HostExists::Wait);
        assert_eq!(host_exists_verdict(first, first + Duration::from_millis(29_900), true), HostExists::Wait);
        assert_eq!(host_exists_verdict(first, first + Duration::from_secs(30), true), HostExists::Fail);
        assert_eq!(host_exists_verdict(first, first + Duration::from_secs(8), false), HostExists::Fail, "no loss: 8 s");
    }

    /// Spec 2026-12-07b/06 (`link_lifecycle`): a member whose link just ended is passed over until one reading of the
    /// member list (every 250 ms) no longer has it, or for 30 s.
    #[test]
    fn the_skipped_peer_waits_until_seen_gone_or_30_s() {
        let t0 = Instant::now();
        let skip = Skip { peer: 7, since: t0 };
        assert_eq!(host_skip(&skip, true, t0), SkipVerdict::Skip);
        assert_eq!(host_skip(&skip, true, t0 + Duration::from_millis(29_750)), SkipVerdict::Skip);
        assert_eq!(host_skip(&skip, false, t0 + Duration::from_millis(250)), SkipVerdict::SeenGone);
        assert_eq!(host_skip(&skip, true, t0 + Duration::from_secs(30)), SkipVerdict::TimedOut);
        assert_eq!(host_skip(&skip, false, t0 + Duration::from_secs(31)), SkipVerdict::SeenGone, "gone wins");
    }

    unsafe extern "C" fn fake_send(_: *mut c_void, _: *const SteamNetworkingIdentity, _: *const c_void, _: u32, _: i32, _: i32) -> i32 {
        RESULT_OK
    }
    unsafe extern "C" fn fake_receive(_: *mut c_void, _: i32, _: *mut *mut SteamNetworkingMessage, _: i32) -> i32 {
        0
    }
    unsafe extern "C" fn fake_accept(_: *mut c_void, _: *const SteamNetworkingIdentity) -> bool {
        true
    }
    unsafe extern "C" fn fake_close(_: *mut c_void, identity: *const SteamNetworkingIdentity) -> bool {
        // SAFETY: the test passes its own identity.
        unsafe { (*identity).steam_id() == Some(42) }
    }

    /// Spec 2026-12-07b/06: `CloseSessionWithUser` is optional; unbound, a close answers false and calls nothing.
    #[test]
    fn close_is_optional_when_unbound() {
        let net = |close: Option<CloseSessionFn>| Networking {
            iface: std::ptr::null_mut(),
            send: fake_send,
            receive: fake_receive,
            accept: fake_accept,
            close,
        };
        assert!(!net(None).close_session(42));
        assert!(net(Some(fake_close)).close_session(42));
        assert!(!net(Some(fake_close)).close_session(43), "Steam's own answer is passed on");
    }
}
