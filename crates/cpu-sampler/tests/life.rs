//! One sampler's life from outside. A single test: the sampler exists once per process.
use std::time::{Duration, Instant};

use cpu_sampler::{Config, StartError, frame_begin, set_phase, start, stats, stop};

fn play(ms: u64) {
    let t = Instant::now();
    let mut x = 1u64;
    while t.elapsed() < Duration::from_millis(ms) {
        frame_begin();
        set_phase(7);
        let f = Instant::now();
        while f.elapsed() < Duration::from_millis(4) {
            x = std::hint::black_box(x.wrapping_mul(3) ^ 5);
        }
    }
}

#[test]
fn start_stop_restart_and_every_way_to_end() {
    let file = |n: &str| std::env::temp_dir().join(format!("cpu-sampler-life-{}-{n}.csp", std::process::id()));
    let files = ["a", "b", "c", "d"].map(file);
    files.iter().for_each(|f| drop(std::fs::remove_file(f)));

    // Without a sampler everything is a no-op.
    frame_begin();
    set_phase(1);
    assert!(stop().is_none() && stats().is_none());

    // Nothing is looked at before the first frame.
    start(Config::new(&files[0])).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(matches!(start(Config::new(&files[1])), Err(StartError::AlreadyRunning)));
    let s = stop().unwrap();
    assert_eq!((s.holds, s.ended.as_deref()), (0, Some("stopped")));

    // A file is never overwritten.
    assert!(matches!(start(Config::new(&files[0])), Err(StartError::File(_))));

    // A normal run, then frames stop: no holds any more.
    start(Config::new(&files[1])).unwrap();
    play(1500);
    std::thread::sleep(Duration::from_millis(1700));
    let before = stats().unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(stats().unwrap().holds, before.holds);
    let s = stop().unwrap();
    assert!(s.main_samples > 100 && s.covered_frames > 200, "{s:?}");
    assert!(s.held_us_per_frame < 200.0, "{s:?}");
    assert_eq!(std::fs::metadata(&files[1]).unwrap().len(), s.file_bytes);

    // The main thread ends: the sampler ends by itself, and a new one may start.
    start(Config::new(&files[2])).unwrap();
    std::thread::spawn(|| play(300)).join().unwrap();
    let t = Instant::now();
    let c = Config { frame_gate_ms: 0, cpu_budget_permille: 0, ..Config::new(&files[3]) };
    // (With frames gone the gate closes first; stop is always possible.)
    assert!(stop().unwrap().holds > 0 && t.elapsed() < Duration::from_secs(2));

    // Over its budget: it ends by itself within seconds.
    start(c).unwrap();
    let t = Instant::now();
    while stats().unwrap().ended.is_none() && t.elapsed() < Duration::from_secs(15) {
        play(100);
    }
    assert!(stats().unwrap().ended.unwrap().contains("processor budget"));
    assert!(stop().is_some());
    files.iter().for_each(|f| drop(std::fs::remove_file(f)));
}
