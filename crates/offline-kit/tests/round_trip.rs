//! The whole way once: the test target runs, is copied, ends, and its functions are replayed and compared.

#![cfg(feature = "tools")]

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn replay(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_replay")).args(args).output().unwrap()
}
fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)
}

#[test]
fn a_snapshot_of_the_test_target_replays_and_a_one_bit_fault_is_found() {
    round_trip("clone", &[]);
}

/// The same when Windows cannot clone the process: it stands still, and the file takes the way over another folder.
#[test]
fn a_direct_copy_replays_just_as_well() {
    let staging = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("staging-{}", std::process::id()));
    round_trip("direct", &["--direct", "--staging", &staging.to_string_lossy()]);
    assert!(!staging.exists());
}

fn round_trip(way: &str, more: &[&str]) {
    let dir = Folder(Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("round-trip-{way}-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let at = |n: &str| dir.0.join(n).to_string_lossy().into_owned();
    let truth = at("truth.txt");

    let dll = Path::new(env!("CARGO_BIN_EXE_replay")).with_file_name("examples").join("dummy_replacement.dll");

    let mut dummy = Command::new(env!("CARGO_BIN_EXE_dummy"))
        .args(["--seconds", "4", "--snap-at", "1.5", "--busy", "2", "--truth", &truth, "--dll", &dll.to_string_lossy()])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let taken = Command::new(env!("CARGO_BIN_EXE_snapshot"))
        .args(["--pid", &dummy.id().to_string(), "--max", "1", "--verify", "--dir", &at("")])
        .args(more)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(taken.status.success(), "{}", text(&taken));
    assert_eq!(text(&taken).contains("copied directly"), way == "direct", "{}", text(&taken));
    assert!(dummy.wait().unwrap().success());
    let verified = std::fs::read_dir(&dir.0).unwrap().flatten().find(|e| e.file_name().to_string_lossy().starts_with("verify-tag-")).unwrap();
    let verified = std::fs::read_to_string(verified.path()).unwrap();
    assert!(verified.starts_with("ok snap-001") && verified.contains("GB in"), "{verified}");
    let snap = at("snap-001");
    assert!(dir.0.join("snap-001/README - PRIVATE, DO NOT SHARE.txt").exists());

    // Without the two permissions both calls are refused by name.
    let t = text(&replay(&["check-dummy", &snap, &truth, "--seh"]));
    for expected in ["!SetEvent", "calls dummy_replacement.dll!inner_same", "2 problems"] {
        assert!(t.contains(expected), "{expected} is missing in\n{t}");
    }
    let checked = replay(&["check-dummy", &snap, &truth, "--seh", "--no-wake", "--allow", "dummy_replacement.dll"]);
    let t = text(&checked);
    assert!(checked.status.success(), "{t}");
    for expected in [
        "KERNEL32.DLL!",
        "it probably waits for another thread",
        "waits for a lock that another thread holds",
        "reads 0x0",
        "recorded call: same result as live",
    ] {
        assert!(t.contains(expected), "{expected} is missing in\n{t}");
    }

    let calls = truth.clone() + ".calls";
    let compare = |index: &str, function: &str, more: &[&str]| {
        let with = format!("{}:{function}", dll.display());
        let mut args = vec!["compare", &snap, "--calls", &calls, "--index", index, "--no-time", "--with", &with];
        args.extend(more);
        let o = replay(&args);
        (o.status.success(), text(&o))
    };
    let (ok, t) = compare("1", "skin_same", &[]);
    assert!(ok && t.contains("BIT-EXACT"), "{t}");
    let (ok, t) = compare("1", "skin_one_bit", &[]);
    assert!(!ok && t.contains("DIFFERENT: 1 differing words") && t.contains("1 float steps apart"), "{t}");
    let (ok, t) = compare("1", "skin_one_bit", &["--ulp", "1"]);
    assert!(ok && t.contains("WITHIN TOLERANCE"), "{t}");
    let (ok, t) = compare("0", "tree_same", &["--ret", "i64"]);
    assert!(ok, "{t}");
    let (ok, t) = compare("0", "tree_strays", &["--ret", "i64"]);
    assert!(!ok && t.contains("RETURN VALUE differs") && t.contains("1 differing words"), "{t}");

    // Arguments of an inner function from the snapshot alone: task list, replay of the tasks, breakpoint.
    let truth_text = std::fs::read_to_string(&truth).unwrap();
    let line = |k: &str| truth_text.lines().find_map(|l| l.strip_prefix(k)).unwrap().trim().to_string();
    let tasks = at("tasks.calls");
    let t = text(&replay(&["tasks", &snap, "--layout", &line("layout").replace(' ', ","), "--out", &tasks]));
    assert!(t.contains("3 tasks") && t.contains("1/0 HavokBehavior") && t.contains("1/1 LocationUpdate_PrePhysics_Parallel"), "{t}");
    let inner = at("inner.calls");
    let t = text(&replay(&["harvest", &snap, "--calls", &tasks, "--all", "--at", &format!("0x{}", line("inner ")), "--out", &inner]));
    assert!(t.contains("6 calls written"), "{t}");
    let with = format!("{}:inner_same", dll.display());
    let t = text(&replay(&["compare", &snap, "--calls", &inner, "--all", "--no-time", "--with", &with]));
    assert!(t.contains("6 equal, 0 different, 0 could not run"), "{t}");
}
