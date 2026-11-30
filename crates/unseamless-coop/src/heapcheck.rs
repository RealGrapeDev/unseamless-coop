//! `[debug] heap_check`: find which feature damages the process heap, in one run.
//!
//! First live start on 2.7.2.0 (2026-11-30): the game died on quit with `STATUS_HEAP_CORRUPTION`
//! inside its own shutdown code, i.e. the process heap had been damaged earlier, by something that
//! ran while playing. Runs with features switched off narrowed it to a handful. This settles it
//! without more runs: around every feature tick the process heap is validated before and after
//! (`HeapValidate`), so the first damaged check names when it happened:
//!
//! - clean before, damaged after: the feature that just ticked damaged it;
//! - already damaged before a tick: it happened between ticks (game code, another mod, or something
//!   a feature set up that the game used later), after the last clean check, which is logged too.
//!
//! The first damage is reported once, loudly, then checking stops (a damaged heap stays damaged).
//! Validation walks the whole heap, so it is rate-limited to a time budget per second; the log
//! reports how often it ran and what it cost. Off by default: a diagnostic, never for play.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::System::Memory::{GetProcessHeap, HEAP_FLAGS, HeapValidate};

/// At most this much validation time per wall-clock second (about 15 % of a 60 fps second).
const BUDGET_PER_SECOND: Duration = Duration::from_millis(150);
/// A clean-heap progress line every this often.
const REPORT_EVERY: Duration = Duration::from_secs(15);

static ENABLED: AtomicBool = AtomicBool::new(false);

struct State {
    window_start: Instant,
    spent_in_window: Duration,
    checks: u64,
    skipped: u64,
    total: Duration,
    slowest: Duration,
    last_report: Instant,
    last_clean: Option<(Instant, &'static str)>,
    done: bool,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// Turn checking on (from the config at install).
pub fn enable() {
    let now = Instant::now();
    if let Ok(mut s) = STATE.lock() {
        *s = Some(State {
            window_start: now,
            spent_in_window: Duration::ZERO,
            checks: 0,
            skipped: 0,
            total: Duration::ZERO,
            slowest: Duration::ZERO,
            last_report: now,
            last_clean: None,
            done: false,
        });
    }
    ENABLED.store(true, Ordering::Relaxed);
    let (ok, took) = validate();
    log::warn!(
        "heap check ON (diagnostic): process heap {} at start, one validation took {} us",
        if ok { "clean" } else { "ALREADY DAMAGED" },
        took.as_micros()
    );
}

/// Whether this tick should be bracketed by checks (enabled, not finished, within the budget).
pub fn wanted() -> bool {
    if !ENABLED.load(Ordering::Relaxed) {
        return false;
    }
    let Ok(mut guard) = STATE.lock() else { return false };
    let Some(s) = guard.as_mut() else { return false };
    if s.done {
        return false;
    }
    let now = Instant::now();
    if now.duration_since(s.window_start) >= Duration::from_secs(1) {
        s.window_start = now;
        s.spent_in_window = Duration::ZERO;
    }
    if s.spent_in_window >= BUDGET_PER_SECOND {
        s.skipped += 1;
        return false;
    }
    true
}

/// Validate before a tick. Returns whether the heap was clean.
pub fn before() -> bool {
    let (ok, took) = validate();
    account(took);
    ok
}

/// Validate after `feature` ticked, and report the first damage found.
pub fn after(feature: &'static str, clean_before: bool) {
    let (ok, took) = validate();
    let Ok(mut guard) = STATE.lock() else { return };
    let Some(s) = guard.as_mut() else { return };
    account_into(s, took);
    let now = Instant::now();
    match (clean_before, ok) {
        (true, true) => {
            s.last_clean = Some((now, feature));
            if now.duration_since(s.last_report) >= REPORT_EVERY {
                s.last_report = now;
                log::info!(
                    "heap check: clean; {} validations, {} ticks skipped for time, average {} us, slowest {} us",
                    s.checks,
                    s.skipped,
                    (s.total.as_micros() / u128::from(s.checks.max(1))),
                    s.slowest.as_micros()
                );
            }
        }
        (true, false) => {
            s.done = true;
            log::error!(
                "HEAP CHECK: the process heap was damaged DURING feature '{feature}' (clean right before its \
                 tick, damaged right after). Checking stops."
            );
        }
        (false, _) => {
            s.done = true;
            let since = match s.last_clean {
                Some((t, f)) => format!("the last clean check was after feature '{f}', {} ms earlier", now.duration_since(t).as_millis()),
                None => "no clean check was recorded before".to_string(),
            };
            log::error!(
                "HEAP CHECK: the process heap was already damaged before feature '{feature}' ticked, so it \
                 happened BETWEEN feature ticks ({since}). Checking stops."
            );
        }
    }
}

fn account(took: Duration) {
    if let Ok(mut guard) = STATE.lock()
        && let Some(s) = guard.as_mut()
    {
        account_into(s, took);
    }
}

fn account_into(s: &mut State, took: Duration) {
    s.checks += 1;
    s.total += took;
    s.spent_in_window += took;
    s.slowest = s.slowest.max(took);
}

/// `HeapValidate` on the process heap (the heap the game's shutdown found damaged).
fn validate() -> (bool, Duration) {
    let start = Instant::now();
    // SAFETY: validating our own process's default heap; the call only reads heap metadata (it
    // takes the heap lock, so it is safe against concurrent allocation on other threads).
    let ok = match unsafe { GetProcessHeap() } {
        Ok(heap) => unsafe { HeapValidate(heap, HEAP_FLAGS(0), None) }.as_bool(),
        Err(_) => true,
    };
    (ok, start.elapsed())
}
