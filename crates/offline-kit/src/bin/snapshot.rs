//! Waits beside the game and takes snapshots of its memory. See README.md.

use std::path::{Path, PathBuf};
use std::time::Duration;

use offline_kit::meta::State;
use offline_kit::signal::TakerSide;
use offline_kit::take::{Moment, Saved, Target, find, minidump};
use offline_kit::win::Res;

const HELP: &str = "\
snapshot --dir FOLDER [--max N] [--pid ID | --exe NAME]
    Waits for the game and takes a snapshot whenever its DLL asks for one, or when you press Enter here.
    --staging FOLDER   on a fast disk. If Windows refuses to clone the game's memory, the game stands still until all of it
                     is on disk: first in this folder, then moved to --dir while the game runs again. Nothing stays there.
    --direct         do not try to clone, always copy that way
    --verify         let replay.exe open each finished snapshot; the result goes into verify-tag-N.txt in the folder
                     (ok or FAILED first), which is also how the DLL sees that the writing is over
    --now            take one at once, at no particular place in the frame, and end (works without the DLL)
    --test-minidump FILE   only for comparing: a classic full dump, which holds the game still for long";

fn main() {
    if let Err(e) = run() {
        eprintln!("snapshot: {e}");
        std::process::exit(1);
    }
}

fn run() -> Res<()> {
    let mut dir = None;
    let (mut max, mut pid, mut exe, mut now, mut dump, mut verify) = (4u32, None, "eldenring.exe".to_string(), false, None, false);
    let (mut staging, mut direct) = (None, false);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--dir" => dir = Some(PathBuf::from(value()?)),
            "--max" => max = value()?.parse().map_err(|_| "--max needs a number")?,
            "--pid" => pid = Some(value()?.parse::<u32>().map_err(|_| "--pid needs a number")?),
            "--exe" => exe = value()?,
            "--staging" => staging = Some(PathBuf::from(value()?)),
            "--direct" => direct = true,
            "--now" => now = true,
            "--verify" => verify = true,
            "--test-minidump" => dump = Some(PathBuf::from(value()?)),
            _ => return Err(HELP.into()),
        }
    }
    let dir = dir.ok_or(HELP)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let pid = match pid {
        Some(p) => p,
        None => wait_for(&exe)?,
    };
    let target = Target::open(pid)?;
    println!("{} (process {pid}), exe sha256 {}", target.exe().0, target.exe().1);
    if let Some(file) = dump {
        let s = minidump(&target, pid, &file)?;
        println!("minidump: {s:.2} s, {:.2} GB", file.metadata().map(|m| m.len()).unwrap_or(0) as f64 / (1u64 << 30) as f64);
        return Ok(());
    }
    target.check_room(&dir)?;
    let mut taker = Taker { target, dir: dir.clone(), staging, direct };
    if now {
        let to = taker.take(Moment::default(), |_| {})?;
        return if verify { check(&to, &dir, 0) } else { Ok(()) };
    }

    // Enter on the console asks for a snapshot at the next frame.
    let (tx, enter) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        while std::io::stdin().read_line(&mut line).is_ok_and(|n| n > 0) && tx.send(()).is_ok() {}
    });
    let mut taken = 0;
    let mut side: Option<TakerSide> = None;
    println!("waiting. Snapshots go to {}", dir.display());
    while taken < max {
        if !find_alive(pid) {
            println!("the game has ended");
            return Ok(());
        }
        let Some(game) = &side else {
            side = TakerSide::open(pid);
            if let Some(s) = &side {
                s.set_ready(true);
                println!("the game's DLL is there. Press Enter for a snapshot at the next frame ({} left)", max - taken);
            } else {
                std::thread::sleep(Duration::from_millis(500));
            }
            continue;
        };
        if enter.try_recv().is_ok() {
            game.want(100 + taken);
        }
        let Some(r) = game.wait(200) else { continue };
        let mut copied = false;
        let result = taker.take(Moment { frame: r.frame, tag: r.tag, thread: r.thread }, |ok| {
            copied = ok;
            game.answer(ok);
        });
        // Not copied: the game knows, and may ask again. Copied, but lost on the way to its folder: it waits for the note.
        taken += u32::from(copied);
        match result {
            Ok(to) if verify => check(&to, &dir, r.tag)?,
            Ok(_) => {}
            Err(e) => {
                println!("no snapshot: {e}");
                if copied && verify {
                    note(&dir, r.tag, &format!("FAILED: {e}"))?;
                }
            }
        }
        println!("{} left", max - taken);
    }
    Ok(())
}

struct Taker {
    target: Target,
    dir: PathBuf,
    staging: Option<PathBuf>,
    /// Set for good once Windows has refused to clone: it will not change its mind, and each try costs a pause.
    direct: bool,
}

impl Taker {
    /// Takes one snapshot, by a clone or else directly. `answer` runs exactly once, as soon as the memory is copied (and in
    /// the direct way before the game goes on) or when there will be no copy.
    fn take(&mut self, moment: Moment, answer: impl FnOnce(bool)) -> Res<PathBuf> {
        let mut answer = Some(answer);
        let result = self.try_take(moment, &mut |ok| {
            if let Some(a) = answer.take() {
                a(ok);
            }
        });
        if let Some(a) = answer {
            a(false);
        }
        result
    }

    fn try_take(&mut self, moment: Moment, answer: &mut dyn FnMut(bool)) -> Res<PathBuf> {
        self.target.check_room(&self.dir)?;
        let n = (1..).find(|n| !self.dir.join(format!("snap-{n:03}")).exists()).unwrap();
        let to = self.dir.join(format!("snap-{n:03}"));
        let memory = if self.direct { Ok(()) } else { self.target.check_memory() };
        if let Err(why) = &memory {
            println!("{why}: copying directly instead");
        }
        if !self.direct && memory.is_ok() {
            // For the log: why Windows refuses is not known (error 1450), perhaps too little free memory for the pages of
            // the graphics card, which a clone really copies.
            let (free, promise) = offline_kit::win::free_memory();
            let start = std::time::Instant::now();
            match self.target.freeze() {
                Ok(frozen) => {
                    answer(true);
                    println!(
                        "game stood still for {:.1} ms (freeze and registers {:.1}, clone {:.1}); {:.1} GB promised for the copy; writing",
                        frozen.pause_us as f64 / 1e3,
                        frozen.freeze_us as f64 / 1e3,
                        frozen.clone_us as f64 / 1e3,
                        gb(frozen.commit)
                    );
                    // The clone goes at the end of this, so the game's pages are its own again before the check.
                    let saved = self.target.save(&frozen, &to, moment.frame, moment.tag, moment.thread)?;
                    report(&to, &saved);
                    return Ok(to);
                }
                Err(e) => {
                    println!(
                        "{e} after {:.1} s, with {:.1} GB of memory free, {:.1} GB more to promise, {:.1} GB private in the game",
                        start.elapsed().as_secs_f64(),
                        gb(free),
                        gb(promise),
                        gb(self.target.private_bytes())
                    );
                    println!("copying directly from now on, the game stands still meanwhile");
                    self.direct = true;
                }
            }
        }
        let saved = self.target.copy_held(&to, self.staging.as_deref(), moment, answer)?;
        let s = saved.meta.pause_us as f64 / 1e6;
        println!("game stood still for {s:.1} s, {:.2} GB/s, copied directly; every thread was checked to stand still", gb(saved.written) / s);
        report(&to, &saved);
        Ok(to)
    }
}

fn find_alive(pid: u32) -> bool {
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    // SAFETY: plain calls; the handle is closed by its wrapper.
    unsafe {
        OpenProcess(PROCESS_SYNCHRONIZE, false, pid)
            .is_ok_and(|h| WaitForSingleObject(offline_kit::win::Handle(h).0, 0) == windows::Win32::Foundation::WAIT_TIMEOUT)
    }
}

fn wait_for(exe: &str) -> Res<u32> {
    println!("waiting for {exe}");
    loop {
        match find(exe)[..] {
            [] => std::thread::sleep(Duration::from_secs(1)),
            [pid] => return Ok(pid),
            _ => return Err(format!("more than one {exe} is running; use --pid")),
        }
    }
}

fn note(dir: &Path, tag: u32, text: &str) -> Res<()> {
    // Written beside and renamed: whoever waits for the file never sees half of it.
    let (part, to) = (dir.join(format!("verify-tag-{tag}.part")), dir.join(format!("verify-tag-{tag}.txt")));
    std::fs::write(&part, text).and_then(|()| std::fs::rename(&part, &to)).map_err(|e| format!("{}: {e}", to.display()))
}

/// Lets `replay.exe` beside this program open the snapshot, the way it is used later.
fn check(snap: &Path, dir: &Path, tag: u32) -> Res<()> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let replay = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("replay.exe");
    let result = std::process::Command::new(&replay).arg("info").arg(snap).creation_flags(NO_WINDOW).output();
    let name = snap.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let text = match result {
        Ok(o) if o.status.success() => format!("ok {name}\n{}", String::from_utf8_lossy(&o.stdout)),
        Ok(o) => format!("FAILED: {name}: {}", String::from_utf8_lossy(&o.stderr).trim()),
        Err(e) => format!("FAILED: {name}: replay.exe did not start ({e})"),
    };
    println!("verified: {}", text.lines().next().unwrap_or_default());
    note(dir, tag, &text)
}

fn gb(b: u64) -> f64 {
    b as f64 / (1u64 << 30) as f64
}

fn report(to: &Path, s: &Saved) {
    println!(
        "{}: frame {}, tag {}, {:.2} GB on disk after {:.1} s, {} regions, {} threads, {} modules",
        to.display(),
        s.meta.frame,
        s.meta.tag,
        gb(s.written),
        s.seconds,
        s.cloned_regions,
        s.meta.threads.len(),
        s.meta.modules.len()
    );
    for (state, _, text) in State::ALL {
        let b: u64 = s.meta.regions.iter().filter(|r| r.state == state).map(|r| r.size).sum();
        println!("  {:9.3} GB {text}", gb(b));
    }
}
