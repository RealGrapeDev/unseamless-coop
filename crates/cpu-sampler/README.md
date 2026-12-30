# cpu-sampler

A small sampling CPU profiler that runs inside the game, plus a tool that turns its file into a ranking of functions.
It answers: which game functions and task groups cost the main thread and the job workers their time, in normal and in
slow frames. For ELDEN RING 2.7.2.0 on the owner's own PC, offline or private co-op. Off until the host DLL starts it.

It has run in the game twice (two sessions of 17 minutes, 2026-12-29).

`render-tune` starts it in a profiling session and nowhere else (`crates/render-tune/src/profile.rs`, cargo feature
`profile-session`: the DLL friends get does not contain it; the session:
`scripts/win/profile-session.ps1`). `node tool/session.cjs FOLDER` turns such a session's folder into a report.

## Link it

```toml
[dependencies]
cpu-sampler = { path = "../cpu-sampler" }
```

```rust
// Once, from a normal thread (not DllMain), after all hooks are placed. The file must not exist yet.
let mut c = cpu_sampler::Config::new(log_dir.join("cpu-20261228-2100.csp"));
c.on_event = Some(|line| log::info!("{line}"));
if let Err(e) = cpu_sampler::start(c) { log::warn!("{e}"); }

cpu_sampler::frame_begin();          // main thread, first thing in every frame (0x140DED8D0, or the FrameBegin task)
cpu_sampler::set_phase(group_id);    // main thread, before each task group: 0x00..=0xA8 are the game's own group numbers

let totals = cpu_sampler::stop();    // when the shutdown loop (0x140DED4B0) starts, and before unloading the DLL
```

- `pause(true)` holds it back and `pause(false)` lets it go on: blocks with and without it show what it costs.
- `frame_begin` and `set_phase` cost some 10 ns and do nothing while the sampler is off.
- A phase lasts until the next `set_phase`. Use numbers from 0x100 up for places of your own (limiter, Present) and name
  them in `Config::phase_names`. The tool reads the game's group names from the exe.
- `stats()` gives the totals, renewed once a second, and why the sampler ended if it did.
- The thread that first calls `frame_begin` is taken as the main thread.
- The sampler holds its own reference to the DLL that contains it, so the DLL cannot vanish under it.

## Read the output

```
node tool/report.cjs FILE.csp [--top 40] [--json OUT.json] [--dll path/to/ERSS.dll]
```

Node only, no packages; the exe is read, never changed. All numbers are milliseconds per frame, one column for normal
and one for slow frames (over 1.3 times the usual length and 2 ms over it; `Config::slow_frame_us` sets a fixed limit).

| Section | Meaning |
|---|---|
| Main thread and workers | working against waiting or spinning; each worker next to the time Windows counted for it. A large difference means its samples are not to be trusted |
| Processor time of all threads | counted by Windows, also for threads that are never sampled |
| By module | game, driver, ERSS, system |
| Waiting and spinning | sleeping, locks, and the known busy loops (limiter, join on the job workers) by name |
| By phase | the task groups |
| Functions by their own time | where to look for something to rewrite. `<-` is the main caller |
| Functions with everything they call | from the call chains |

Names come from `tool/known.json` (add to it), the SDK's table, C++ class names in the exe (`Class virtual 5`), else a
text the function uses. `[file:line]` is where our notes mention the address.

A difference of less than about three times `ms / sqrt(samples)` between two functions means nothing.

## What it does to the game

About every 3.5 ms it stops one thread, copies its registers and up to 8 KB of its stack, and lets it go.

- **While a thread is stopped** there are only four system calls on memory that already exists: no allocation, lock,
  log or loader call. A stop is always followed by its resume.
- **Waiting threads are not stopped.** A query that does not disturb the thread tells whether and in which system call it
  waits. Exception: the first 4 times the main thread waits in a new place, to get the call chain. (The game uses
  `PulseEvent`; stopping a thread that waits for one could make it miss the pulse.) `wait_stacks = 0` turns this off.
- **The call chain is worked out after the thread runs again**, from the copy and the exe's own unwind tables. Windows'
  unwinder is not used, because it can need locks and live stack memory. Whole stacks would fill the file in seconds, so
  the chain is computed at once and stored as a tree. Our unwinder agrees with Windows' at 99.9 % of 1.2 million places
  in the game's exe; the rest are positions inside an instruction and jumps between pieces of one function.
- **Frame budget 200 us**, all stopped threads together. That does not allow 1 kHz: a stop costs 20-35 us, so the main
  thread gets 200-250 samples a second. Raise `frame_budget_us` for more. Late in a long frame samples get rarer and
  count for more.
- **Processor budget 1 % of a core** (measured 0.6-0.9 %; the first second, which reads the function tables, up to 1.3 %).
- It stops by itself after 3 seconds over the frame budget, 5 seconds over the processor budget, when stopping threads
  keeps taking long, or when the file is full.
- **No samples when the last `frame_begin` is over 0.5 s ago**, so not while the game starts, ends or hangs.
- The file has a limit (64 MB). Past half of it only every second 10 s window is sampled, past 3/4 every fourth, and so on.
  Expect about 1 MB a minute at most.
- The file holds module names without folders, thread names, addresses and times.

### The loader lock

`ExitProcess` kills all other threads. If it kills the sampler just after that stopped the exiting thread, the game hangs
for ever. This really happened in the tests: 5 of 4000 processes. `ExitProcess` does this under the loader lock, so the
sampler holds that lock around every stop (try only, taken before and given back after): 0 of 8200. While
another thread loads a DLL the sampler looks away; that time is spread over what was seen in the same phase.

## Limits

- The sampler can only wake on Windows' 0.5 ms timer marks. Threads that wake by a timer themselves are over-counted
  (compare with the time Windows counted). If the frames start in step with the marks, the tool says so.
- Protected (Arxan) code can lack unwind data: chains end there, marked in the report's fourth line.
- A thread inside a long driver call stops only when it leaves it. The sampler then waits, with the loader lock held.
- Thread names (`FD4JobWorker`, `GXWorkerThread`, `GXRenderThread`, `HavokWorkerThread`) come from the exe's texts. If
  none exists at run time, the busiest threads started by the exe are taken.

## Tests

```
cargo test --offline -p cpu-sampler                                                 # from the workspace root
CPU_SAMPLER_EXE=".../eldenring.exe" cargo test --offline --release -p cpu-sampler -- --ignored   # unwinder against the game's exe
node tool/selftest.cjs                                                              # offline tool against the game's exe
node tool/session-selftest.cjs FOLDER                                               # session report; how to make FOLDER: its first lines
cargo build --offline --release -p cpu-sampler --examples                           # then, in the examples folder:
dummy_game calm 80 X.csp ; node tool/verify.cjs X.csp dummy_game.exe                # accuracy
dummy_game run 80 X.csp      # the same amid heap, lock, loader and thread churn, and another thread suspending workers
dummy_game hard 90 X.csp     # 2800 stops a second, to provoke a deadlock
dummy_game overhead 40 X.csp ; node tool/overhead.cjs X.csp
dummy_game exits 1000        # processes ending in the middle of sampling
dummy_game unload 100        # DLL loaded, used, unloaded
```

The build's output is in `target/x86_64-pc-windows-msvc/release` (the repo's cargo settings apply here).
