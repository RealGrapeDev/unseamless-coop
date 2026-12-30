//! The offline side: looks into a snapshot, replays functions in it, compares a replacement. See README.md.

use std::path::{Path, PathBuf};
use std::time::Duration;

use offline_kit::calls::{self, Call};
use offline_kit::host::{Comparison, Host, Outcome, Returns, median};
use offline_kit::meta::State;
use offline_kit::snap::Snap;
use offline_kit::tasks::{self, GAME, Layout};
use offline_kit::win::{self, Doing, Res};
use offline_kit::{PREFERRED_BASE, frames, qpc, qpc_frequency, tsc};

const HELP: &str = "\
replay info SNAP                     what the snapshot holds
replay coverage SNAP                 map it and say how much sits at its original address
replay tasks SNAP [--out FILE]       the game's task objects, in frame order; FILE gets them as calls
replay objects SNAP --vtable ADDR    every object of a class
replay run SNAP CALL                 replay a call, list what it touches, time it
replay compare SNAP CALL --with DLL:FUNCTION [--ulp N]
                                     run original and replacement from the same state, compare every byte, time both
replay harvest SNAP CALL --at ADDR --out FILE [--max N]
                                     run CALL and record every call it makes to ADDR, with the exact memory
replay frames BEFORE AFTER           compare two frame logs at equal places

SNAP     a snapshot folder
CALL     --calls FILE [--index N | --all]   or   --fn ADDR [--args A,B,C,...]
ADDR     as in the notes (exe at 0x140000000)
Options  --ret none|bool|i32|i64|f32|f64|vec   what the function returns (default none, both registers are shown)
         --seh           let the game's own exception handlers work
         --no-wake       signals to other threads succeed and wake nobody (for harvesting from code that shares work)
         --allow MODULE  code of this other module may run too
         --plain         ignore the memory recorded with the call, use the snapshot's
         --timeout S     give a call up after S seconds (default 10)
         --no-time       skip the timing";

#[derive(Default)]
struct Args {
    words: Vec<String>,
    named: Vec<(String, String)>,
}

const FLAGS: [&str; 5] = ["seh", "plain", "no-time", "all", "no-wake"];

impl Args {
    fn read() -> Res<Args> {
        let mut a = Args::default();
        let mut it = std::env::args().skip(1);
        while let Some(w) = it.next() {
            match w.strip_prefix("--") {
                Some(f) if FLAGS.contains(&f) => a.named.push((f.into(), String::new())),
                Some(f) => a.named.push((f.into(), it.next().ok_or_else(|| format!("--{f} needs a value"))?)),
                None => a.words.push(w),
            }
        }
        Ok(a)
    }
    fn get(&self, name: &str) -> Option<&str> {
        self.named.iter().find(|n| n.0 == name).map(|n| &*n.1)
    }
    fn number(&self, name: &str) -> Res<Option<u64>> {
        self.get(name).map(number).transpose()
    }
    fn word(&self, i: usize) -> Res<&str> {
        self.words.get(i).map(String::as_str).ok_or_else(|| HELP.into())
    }
}

fn number(s: &str) -> Res<u64> {
    let s = s.trim();
    match s.strip_prefix("0x") {
        Some(h) => u64::from_str_radix(h, 16),
        None => s.parse(),
    }
    .map_err(|_| format!("not a number: {s} (hex needs 0x)"))
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("__agent") {
        offline_kit::agent::agent_main();
    }
    if let Err(e) = run() {
        eprintln!("replay: {e}");
        std::process::exit(1);
    }
}

fn run() -> Res<()> {
    let a = Args::read()?;
    match a.words.first().map(String::as_str) {
        Some("info") => info(&Snap::open(Path::new(a.word(1)?))?),
        Some("coverage") => coverage(&Host::start(Path::new(a.word(1)?))?),
        Some("tasks") => list_tasks(&a)?,
        Some("objects") => {
            let s = Snap::open(Path::new(a.word(1)?))?;
            let v = s.meta.from_notes(a.number("vtable")?.ok_or(HELP)?);
            let found = s.objects(v, a.number("max")?.unwrap_or(100_000) as usize);
            println!("{} objects of {}", found.len(), s.class(v).unwrap_or("an unnamed class".into()));
            found.iter().for_each(|o| println!("{o:#x}"));
        }
        Some("run") => {
            let (mut h, list) = host_and_calls(&a)?;
            for c in list {
                replay(&mut h, &c, &a)?;
            }
        }
        Some("compare") => compare(&a)?,
        Some("harvest") => harvest(&a)?,
        Some("frames") => {
            let load = |p: &str| frames::parse(&std::fs::read(p).doing(p)?).ok_or(format!("{p} is not a frame log"));
            let (before, after) = (load(a.word(1)?)?, load(a.word(2)?)?);
            for (k, v) in &before.0 {
                let other = after.0.get(k).map_or("missing", |s| s);
                if other != v {
                    println!("setting differs: {k}: {v} -> {other}");
                }
            }
            let c = frames::compare(&before.1, &after.1);
            println!("{} equal places, {} frames", c.places, c.frames);
            if c.frames > 0 {
                println!(
                    "work per frame: {:.0} us -> {:.0} us ({:+.1} %)",
                    c.before_us,
                    c.after_us,
                    (c.after_us / c.before_us - 1.0) * 100.0
                );
            }
        }
        Some("check-dummy") => check_dummy(&a)?,
        _ => return Err(HELP.into()),
    }
    Ok(())
}

fn gb(b: u64) -> f64 {
    b as f64 / (1u64 << 30) as f64
}

fn info(s: &Snap) {
    let m = &s.meta;
    println!("{} at {:#x}, sha256 {}", m.exe_name, m.exe_base, m.exe_sha256);
    println!("frame {}, tag {}, pause {:.1} ms, main thread {}", m.frame, m.tag, m.pause_us as f64 / 1e3, m.main_thread);
    for (state, _, text) in State::ALL {
        let r = m.regions.iter().filter(|r| r.state == state);
        println!("{:9.3} GB in {:6} regions: {text}", gb(r.clone().map(|r| r.size).sum()), r.count());
    }
    println!("{} modules, {} threads:", m.modules.len(), m.threads.len());
    let mut names: std::collections::BTreeMap<String, usize> = Default::default();
    for t in &m.threads {
        let n = t.name.trim_end_matches(|c: char| c.is_ascii_digit());
        *names.entry(if n.is_empty() { "(no name)".into() } else { n.into() }).or_default() += 1;
    }
    names.iter().for_each(|(n, c)| println!("  {c:4} x {n}"));
    let read = |at: u64, out: &mut [u8]| s.read(at, out);
    println!("thread-local slot of the exe: {:?}", offline_kit::pe::tls_index(&read, m.exe_base));
}

fn coverage(h: &Host) {
    let c = &h.coverage;
    let missing: u64 = c.missing.iter().map(|m| m.1).sum();
    let graphics: u64 = c.missing.iter().filter(|m| m.0 == State::WriteCombined).map(|m| m.1).sum();
    let usable = (c.mapped + c.system) as f64 / (c.committed - graphics).max(1) as f64 * 100.0;
    println!(
        "mapped {:.3} GB of {:.3} GB committed in {} pieces: {usable:.3} % of all but graphics memory",
        gb(c.mapped),
        gb(c.committed),
        c.spans
    );
    println!("  {:9.3} GB Windows DLLs that are the same in this process", gb(c.system));
    println!("  {:9.3} GB at addresses this process needs itself", gb(c.taken));
    println!("  {:9.3} GB never in the file", gb(missing));
    println!("  {:9.3} GB of that stands in as empty graphics memory", gb(c.blank));
    for (s, b) in &c.missing {
        println!("    {:9.3} GB {}", gb(*b), s.text());
    }
}

fn layout(a: &Args) -> Res<Layout> {
    // `--layout` is for the test target, whose task system sits elsewhere.
    let Some(l) = a.get("layout") else { return Ok(GAME) };
    let v = l.split(',').map(|x| u64::from_str_radix(x, 16)).collect::<Result<Vec<_>, _>>().doing("--layout")?;
    match v[..] {
        [manager, groups, order, steps, delta] => Ok(Layout { manager, groups, order, steps, delta, time_vtable: 0 }),
        _ => Err("--layout needs five numbers".into()),
    }
}

fn list_tasks(a: &Args) -> Res<()> {
    let s = Snap::open(Path::new(a.word(1)?))?;
    let layout = layout(a)?;
    if a.get("layout").is_none() && s.meta.exe_sha256 != tasks::GAME_SHA256 {
        return Err("the task system's addresses are known only for ELDEN RING 2.7.2.0; this is another exe".into());
    }
    let w = tasks::walk(&s, &layout)?;
    println!(
        "{} tasks, time step {:.4} s, step machine {:?}, workers {:?}",
        w.tasks.len(),
        w.delta,
        w.machine.map(|m| (m.0 as i32, m.1)),
        w.workers
    );
    for (i, t) in w.tasks.iter().enumerate() {
        let place = t.place.map_or("  -  ".into(), |p| format!("{:3}/{}", p.0, p.1));
        println!(
            "{i:4} {place} {} object {:#x} function {}{}",
            t.name(),
            t.object,
            s.meta.name(t.function),
            if t.queued { " (once)" } else { "" }
        );
    }
    if let Some(out) = a.get("out") {
        let calls: Vec<Call> = w.tasks.iter().map(|t| w.call(&s, &layout, t)).collect();
        std::fs::write(out, calls::encode(s.meta.exe_base, &calls)).doing(out)?;
        println!("written to {out}; use them with --calls {out} --index N");
    }
    Ok(())
}

fn new_host(a: &Args) -> Res<Host> {
    let mut h = Host::start(Path::new(a.word(1)?))?;
    h.seh = a.get("seh").is_some();
    h.no_wake = a.get("no-wake").is_some();
    h.allow = a.named.iter().filter(|n| n.0 == "allow").map(|n| n.1.clone()).collect();
    if let Some(s) = a.number("timeout")? {
        h.timeout = Duration::from_secs(s);
    }
    Ok(h)
}

fn host_and_calls(a: &Args) -> Res<(Host, Vec<Call>)> {
    let h = new_host(a)?;
    let mut list = match (a.get("calls"), a.number("fn")?) {
        (Some(file), None) => {
            let (base, list) = calls::decode(&std::fs::read(file).doing(file)?).ok_or("not a calls file")?;
            if base != h.snap.meta.exe_base {
                return Err("these calls were recorded in another run of the game than this snapshot".into());
            }
            if a.get("all").is_some() {
                list
            } else {
                let i = a.number("index")?.unwrap_or(0) as usize;
                vec![list.get(i).cloned().ok_or(format!("the file has {} calls", list.len()))?]
            }
        }
        (None, Some(f)) => {
            let args =
                a.get("args").unwrap_or("").split(',').filter(|s| !s.is_empty()).map(|s| number(s).map(|v| h.snap.meta.from_notes(v)));
            let args = args.collect::<Res<Vec<u64>>>()?;
            vec![Call::simple(&format!("{f:#x}"), h.snap.meta.from_notes(f), &args)]
        }
        _ => return Err(HELP.into()),
    };
    if a.get("plain").is_some() {
        list.iter_mut().for_each(|c| c.memory.clear());
    }
    Ok((h, list))
}

/// Nanoseconds per time stamp tick.
fn tick() -> f64 {
    use std::sync::OnceLock;
    static T: OnceLock<f64> = OnceLock::new();
    *T.get_or_init(|| {
        let (t, q) = (tsc(), qpc());
        std::thread::sleep(Duration::from_millis(100));
        (qpc() - q) as f64 * 1e9 / qpc_frequency() as f64 / (tsc() - t) as f64
    })
}

/// How many runs fit into about a third of a second.
fn runs_for(o: &Outcome, cold: bool) -> u32 {
    let ns = o.ticks as f64 * tick() + (o.written.len() * 150 + if cold { o.touched.len() * 3000 } else { 0 }) as f64;
    ((3e8 / ns.max(1.0)) as u32).clamp(5, 1000)
}

struct Times {
    warm: Vec<u64>,
    cold: Vec<u64>,
}

impl Times {
    fn print(&self, who: &str) {
        let ns = |v: u64| v as f64 * tick() / 1e3;
        let at = |v: &[u64], p: usize| {
            let mut v = v.to_vec();
            v.sort_unstable();
            v[(v.len() - 1) * p / 100]
        };
        for (what, v) in [("warm", &self.warm), ("cold", &self.cold)] {
            println!(
                "  {who} {what}: median {:.2} us (10 % {:.2}, 90 % {:.2}, {} runs)",
                ns(median(v)),
                ns(at(v, 10)),
                ns(at(v, 90)),
                v.len()
            );
        }
    }
}

/// Times both functions in turns, so that a change of the processor's clock hits both.
fn time(h: &mut Host, o: &Outcome, targets: &[Option<u64>]) -> Res<Result<Vec<Times>, String>> {
    let mut all: Vec<Times> = targets.iter().map(|_| Times { warm: vec![], cold: vec![] }).collect();
    for _ in 0..3 {
        for (t, times) in targets.iter().zip(&mut all) {
            for cold in [false, true] {
                match h.time(*t, runs_for(o, cold), cold)? {
                    Ok(v) => if cold { &mut times.cold } else { &mut times.warm }.extend(v),
                    Err(e) => return Ok(Err(e)),
                }
            }
        }
    }
    Ok(Ok(all))
}

fn describe(o: &Outcome) {
    println!(
        "  touches {} pages, writes {} pages, changes {} bytes; rax {:#x}, xmm0 {:#x}",
        o.touched.len(),
        o.written.len() - o.brought,
        o.changed,
        o.out.int[0],
        o.out.xmm[0]
    );
    if o.guessed > 0 {
        println!(
            "  READS {} pages of graphics memory that is not in the snapshot (zeros instead): the result is not the game's",
            o.guessed
        );
    }
    if o.emulated > 0 {
        println!("  {} calls of system functions were emulated: their cost is not the real one", o.emulated);
    }
    if let Some(by) = &o.opened_by {
        println!("  exceptions went through Windows (first: {by}); from there on system calls were not caught");
    }
}

fn replay(h: &mut Host, c: &Call, a: &Args) -> Res<()> {
    println!("{} ({})", c.name, h.snap.meta.name(c.function));
    h.prepare(c)?;
    let o = match h.run_once(None)? {
        Ok(o) => o,
        Err(why) => {
            println!("  cannot be replayed: {why}");
            return Ok(());
        }
    };
    describe(&o);
    if a.get("no-time").is_none() {
        match time(h, &o, &[None])? {
            Ok(t) => t[0].print("original"),
            Err(why) => println!("  the timing runs failed: {why}"),
        }
    }
    Ok(())
}

/// Bit-exact, or within the given number of float steps.
fn verdict(c: &Comparison, ret: Returns, ulp: u32) -> (bool, bool) {
    let (x, y) = (ret.of(&c.original.out), ret.of(&c.replacement.out));
    let exact = c.differences.is_empty() && x == y && c.registers_kept;
    let near = |d: &offline_kit::host::Difference| d.steps().is_some_and(|s| s <= ulp);
    let returned = x == y
        || matches!(ret, Returns::Float(4)) && near(&offline_kit::host::Difference { at: 0, original: x as u32, replacement: y as u32 });
    (exact, exact || ulp > 0 && returned && c.registers_kept && c.differences.iter().all(near))
}

fn compare(a: &Args) -> Res<()> {
    let ret = Returns::parse(a.get("ret").unwrap_or("none")).ok_or(HELP)?;
    let ulp = a.number("ulp")?.unwrap_or(0) as u32;
    let (mut h, list) = host_and_calls(a)?;
    let (dll, name) = a.get("with").and_then(|w| w.rsplit_once(':')).ok_or("--with DLL:FUNCTION")?;
    let new = h.load(&PathBuf::from(dll), name)?;
    let (mut equal, mut different, mut failed) = (0, 0, 0);
    for c in &list {
        println!("{} ({}) against {name}", c.name, h.snap.meta.name(c.function));
        h.prepare(c)?;
        let r = match h.compare(new)? {
            Ok(r) => r,
            Err(why) => {
                failed += 1;
                println!("  cannot be compared: {why}");
                continue;
            }
        };
        describe(&r.original);
        let (exact, ok) = verdict(&r, ret, ulp);
        if r.unstable > 0 {
            println!("  {} words change from run to run of the original itself and are left out", r.unstable);
        }
        if ret != Returns::Nothing && ret.of(&r.original.out) != ret.of(&r.replacement.out) {
            println!("  RETURN VALUE differs: {:#x}, replacement {:#x}", ret.of(&r.original.out), ret.of(&r.replacement.out));
        }
        if !r.registers_kept {
            println!("  the replacement does not give back the registers it must keep");
        }
        for d in r.differences.iter().take(10) {
            let f = |b| f32::from_bits(b);
            let steps = d.steps().map_or("not floats".into(), |s| format!("{s} float steps apart"));
            println!(
                "  {}: {:08x} -> {:08x} ({:?} -> {:?}, {steps})",
                h.snap.meta.name(d.at),
                d.original,
                d.replacement,
                f(d.original),
                f(d.replacement)
            );
        }
        println!(
            "  {}: {} differing words in {} changed bytes",
            if exact {
                "BIT-EXACT"
            } else if ok {
                "WITHIN TOLERANCE"
            } else {
                "DIFFERENT"
            },
            r.differences.len(),
            r.original.changed
        );
        if ok {
            equal += 1
        } else {
            different += 1
        }
        if a.get("no-time").is_none() {
            match time(&mut h, &r.original, &[None, Some(new)])? {
                Ok(t) => {
                    t[0].print("original   ");
                    t[1].print("replacement");
                }
                Err(why) => println!("  the timing runs failed: {why}"),
            }
        }
    }
    println!("{equal} equal, {different} different, {failed} could not run");
    if different > 0 { Err("the replacement is not equal".into()) } else { Ok(()) }
}

fn harvest(a: &Args) -> Res<()> {
    let (mut h, list) = host_and_calls(a)?;
    let at = h.snap.meta.from_notes(a.number("at")?.ok_or("--at ADDR")?);
    let out = a.get("out").ok_or("--out FILE")?;
    let max = a.number("max")?.unwrap_or(20) as usize;
    let mut all = vec![];
    for c in &list {
        h.prepare(c)?;
        let (found, end) = h.harvest(at, max.saturating_sub(all.len()).max(1))?;
        println!("{}: {} calls{}", c.name, found.len(), end.map_or_else(|e| format!(", then: {e}"), |()| String::new()));
        all.extend(found);
        if all.len() >= max {
            break;
        }
    }
    for (i, c) in all.iter_mut().enumerate() {
        c.order = i as u64;
    }
    std::fs::write(out, calls::encode(h.snap.meta.exe_base, &all)).doing(out)?;
    println!("{} calls written to {out}", all.len());
    Ok(())
}

/// Checks a snapshot of the test target against what the target did live. `replay check-dummy SNAP TRUTH [DLL]`.
fn check_dummy(a: &Args) -> Res<()> {
    let truth = std::fs::read_to_string(a.word(2)?).doing("the truth file")?;
    let line = |k: &str| truth.lines().filter_map(move |l| l.strip_prefix(k)).map(|l| l.trim().to_string()).collect::<Vec<_>>();
    let mut h = new_host(a)?;
    coverage(&h);
    let mut bad = 0;

    // Two counters per thread that are never more than one step apart: the moment is one moment.
    for p in line("pairs")[0].split_whitespace() {
        let (x, y) = p.split_once(':').unwrap();
        let v = |s: &str| h.snap.u64(u64::from_str_radix(s, 16).unwrap()).unwrap();
        let (x, y) = (v(x), v(y));
        let ok = x - y <= 1;
        bad += u32::from(!ok);
        println!("counters {x} and {y}: {}", if ok { "one moment" } else { "TORN" });
    }

    let (base, list) = calls::decode(&std::fs::read(format!("{}.calls", a.word(2)?)).doing("the calls")?).ok_or("calls file")?;
    assert_eq!(base, h.snap.meta.exe_base);
    for ((case, writes), call) in line("case ").iter().zip(line("writes")).zip(&list) {
        let f: Vec<&str> = case.split(' ').collect();
        let (same, ret, hash) = (f[1] == "1", u64::from_str_radix(f[2], 16).unwrap(), f[3]);
        println!("{}: live {:.2} us warm, {:.2} us cold", f[0], f[4].parse::<f64>().unwrap() / 1e3, f[5].parse::<f64>().unwrap() / 1e3);
        h.seh = f[0] == "guarded_read" && a.get("seh").is_some();
        h.timeout = Duration::from_secs(2);
        h.prepare(call)?;
        let o = match h.run_once(None)? {
            Ok(o) => o,
            Err(why) => {
                println!("  cannot be replayed: {why}");
                bad += u32::from(same && !(f[0] == "guarded_read" && !h.seh));
                continue;
            }
        };
        describe(&o);
        let mut bytes = vec![];
        for w in writes.split_whitespace() {
            let (at, len) = w.split_once('+').unwrap();
            let (at, len) = (u64::from_str_radix(at, 16).unwrap(), usize::from_str_radix(len, 16).unwrap());
            for i in 0..len as u64 {
                let page = (at + i) & !0xFFF;
                bytes.push(o.written.get(&page).map_or_else(|| h.snap.u8(at + i).unwrap(), |p| p[((at + i) & 0xFFF) as usize]));
            }
        }
        let returned = f[0] == "skin" || o.out.int[0] == ret;
        let equal = returned && win::sha256(&bytes) == hash;
        println!(
            "  {}",
            if equal {
                "same result as live"
            } else if same {
                "NOT THE SAME AS LIVE"
            } else {
                "differs from live, as it must"
            }
        );
        bad += u32::from(equal != same);
        if let Ok(t) = time(&mut h, &o, &[None])? {
            t[0].print("replay");
        }
    }
    // The call recorded inside the target, with memory newer than the snapshot.
    if let Some(l) = line("recorded ").first() {
        let v: Vec<u64> = l.split(' ').map(|x| u64::from_str_radix(x, 16).unwrap()).collect();
        let (_, list) =
            calls::decode(&std::fs::read(format!("{}.recorded.calls", a.word(2)?)).doing("the recorded call")?).ok_or("calls file")?;
        h.prepare(&list[0])?;
        let ok = match h.run_once(None)? {
            Ok(o) => {
                let page = &o.written[&(v[3] & !0xFFF)];
                let at = (v[3] & 0xFFF) as usize;
                o.out.int[0] == v[0]
                    && page[at + 16..at + 24] == v[1].to_le_bytes()
                    && page[at + 24..at + 28] == (v[2] as u32).to_le_bytes()
            }
            Err(e) => {
                println!("{e}");
                false
            }
        };
        println!("recorded call: {}", if ok { "same result as live" } else { "NOT THE SAME AS LIVE" });
        bad += u32::from(!ok);
    }
    println!("{PREFERRED_BASE:#x} is the notes' base; {bad} problems");
    if bad > 0 { Err("the check failed".into()) } else { Ok(()) }
}
