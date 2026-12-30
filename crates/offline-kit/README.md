# offline-kit

One play session with ELDEN RING 2.7.2.0 (offline, solo, own install) leaves enough on disk to test a rewritten game
function afterwards without the game: same results, bit for bit, and how fast.

| Program | Does |
|---|---|
| `snapshot.exe` | runs beside the game, copies its memory at a frame boundary |
| `replay.exe` | looks into a copy, runs game functions from it, compares a replacement |
| library (`default-features = false`) | what the in-game DLL needs: signal, call recorder, frame log |
| `dummy.exe`, `examples/dummy_replacement.rs`, `tool/after_restart.py` | the test target; only to prove the kit |

Programs end up in `target/x86_64-pc-windows-msvc/release/`. Nothing is injected, no administrator rights, no settings
are changed. **The game itself has not been run with this kit yet.** Every number below comes from the test target.

**Snapshots are private.** They hold everything the game had in memory: account name, Steam ID, names of players.
Never share them, not in bug reports either. A note beside each one says so. The tools print addresses, numbers, class
names from the exe and engine thread names, never text from the game's data. Delete the folder when the work is done.

## The session

Before:
1. Close what needs memory (browser). Windows must be able to promise as much memory as the game uses, once more.
   60 GB must be free on the target drive. If either is missing, `snapshot.exe` says so and takes nothing.
2. `scripts/win/profile-session.ps1` does all of it by itself, checks included. By hand: start `snapshot.exe --dir FOLDER`,
   then the game. A folder on C: is written about four times faster on this PC (1.9 instead of 0.4 GB/s) and shortens the
   slow phase after each snapshot. `--verify` lets `replay.exe` open each finished copy and leaves the result beside it.

During, for each of the 3 or 4 moments (heavy open field, town, many enemies, boss):
1. Stand still. Press Enter in the window of `snapshot.exe`, or the DLL's own trigger.
2. The game freezes for roughly 0.3 to 1.5 s, then stutters while the copy is written (10-30 s on G:). Wait for the line
   with the size before playing on; the frames in between are marked and not used.
3. Without the DLL: `snapshot.exe --now` works too, but the moment is anywhere in a frame.

After: close the game. Check each folder with `replay info FOLDER`.

## Offline

```
replay coverage SNAP                                       how much sits at its old address
replay tasks    SNAP --out tasks.calls                     every task of the frame, ready to run
replay run      SNAP --calls tasks.calls --index 12        does it run? what does it touch? how long?
replay harvest  SNAP --calls tasks.calls --all --at 0x14.... --out inner.calls --max 50
replay run      SNAP --calls inner.calls --all             the hot function with its real arguments
replay compare  SNAP --calls inner.calls --all --with my.dll:function --ret f32
replay frames   before.okf after.okf                       two sessions, only equal places
```

Addresses are written as in our notes (exe at 0x140000000); the tools translate.

A replacement is a DLL with an exported `extern "C"` function of the same signature. Build it with
`-C target-feature=+crt-static`, because no other DLL may run during a call. It may call game functions at their address in
the snapshot (`replay info` shows the base). Its own globals are not reset between runs.

`compare` runs the original twice and the replacement once from the same state. It compares every written byte, the
caller's stack, the registers a function must keep, and the return value if `--ret` names its type. Words that the original
itself does not repeat are left out and counted. `--ulp N` also accepts floats up to N steps apart, and says so.

Timing: "warm" copies the written pages back and runs again; "cold" also flushes every touched page and the code from all
caches. The real cost in the game lies between the two. Compare original and replacement with each other, not with
numbers from the profiler.

### Arguments of a hot function without a recording

The first session records no calls, because the hot functions are not known yet. A snapshot is enough:
1. `tasks` walks the game's task manager (`[0x1448642A0]`, layout in `src/tasks.rs`) and rebuilds the call the engine makes
   for each registered task, with the frame's time step.
2. `harvest` runs such a task and stops at every entry into the hot function. It saves registers, stack and all memory
   changed up to there: the exact state the function would see. The task may fail later; the calls found stay good.
   `--no-wake` helps with code that hands work to other threads: the signals succeed and nobody comes, so the calling
   thread does the shared work itself until it waits.
3. For a member function, `objects SNAP --vtable ADDR` lists every object of the class; pass one with `--fn ADDR --args OBJ`.
4. In a second session the recorder gets the now known addresses.

## What the in-game DLL must do

```rust
// once, after start
let side = offline_kit::signal::GameSide::new()?;
let recorder = Recorder::new(record::parse(&config_text)?, exe_base, 16 << 20, 200, ticks_per_us); // list empty at first
// first thing in the FrameBegin task, on the main thread
match side.frame_boundary(frame, trigger /* None, or Some(number) for a chosen moment */) {
    Outcome::Taken { .. } => recorder.arm(frame, 2),   // log it; mark this frame and the next 60 FLAG_DISTURBED
    _ => recorder.frame_boundary(frame),
}
// in each hook on a listed function: rsp must point at the return address (ilhook's get_stack(0))
unsafe { recorder.on_call(slot, &regs) };
// when recorder.done(), on another thread: write recorder.finish() into the snapshot folder as recorded.calls
```

- Without a request `frame_boundary` is one memory read. With one, the main thread waits until the copy exists. It gives
  up after 1 s if `snapshot.exe` does not react.
- If `snapshot.exe` dies in the middle, Windows lets the game go on (tested).
- Recorder config, one line per function, at most 32: `NAME ADDRESS [every=N] [per_frame=N] [bytes=N]`. `bytes` is how much
  memory behind each pointer argument is saved with the call. Time limit per frame over all threads: the 4th argument, in us.
- Keep other hooks out of the way, or allow them offline: a hooked function jumps into the DLL that hooked it, and the replay
  stops there with its name. `--allow that.dll` lets it run.

### Frame log, for before/after across sessions

`frames.rs`: a text header, then 56 bytes per frame. The header must have the exe hash, DLL build, resolution, every
graphics setting, ERSS version and settings, and the frame limit.

| Field | From |
|---|---|
| work, simulation | the frame timing part (limiter's wait taken out) |
| camera position, direction | CSCamera `[0x143D699E8]` |
| player position in its map block, block id | the player |
| clock, weather | world time and weather managers |
| near / loaded characters | WorldChrManDbg `[0x143D6D228]` +0xC (updated every frame); character list |
| flags | menu, loading, cutscene, disturbed by a tool |

`replay frames` puts frames into groups (same 4 m square, view in 45 degree steps, 3 hours of the day, weather, number of
enemies) and compares medians only where both sessions have 30 frames. Nothing moves the player.

## How it works

- **Pause.** The process is frozen, registers are read, the address space is cloned copy-on-write (`PssCaptureSnapshot`),
  the process goes on. The clone is written out afterwards, past the file cache, holes left out.
- **Pause without a clone.** On the real game Windows refused to clone (error 1450, 2026-12-29; not reproduced with the test
  target, not even with 7 GB of mapped graphics memory; no flag of the call changes it). Then, or with `--direct`, the process
  stands still until its memory is on disk. `--staging FOLDER` names a folder on a fast disk for that time; the file is moved
  to `--dir` afterwards and deletes itself on every way out. At the end every thread's processor time must be what it was at
  the start. The freeze belongs to a kernel object of `snapshot.exe`: if that program dies, Windows lets the game go on
  (tested by killing it in the middle). After 60 s the copy is given up; 10 s later a watchdog ends the program.
- **Replay.** The child process of `replay.exe` is created suspended; the snapshot is mapped at the original addresses before
  anything else is there. All pages start closed. The first run opens them one fault at a time, which gives the exact pages
  read and written. Later runs have no faults.
- **Nothing real happens.** While a call runs, every Windows DLL is locked. Locks, thread ids, last error, TlsGetValue, clocks
  (standing still) and the Windows heap are emulated in `src/agent.rs`. Any other call ends the replay with the function's name.
- `--seh` hands faults to the game's own exception handlers. That needs Windows' code, so from the first exception on,
  system calls are not caught any more; the output says when that happened.

## Measured with the test target (Ryzen 9 5900X, 16 GB, 2026-12-28)

| | |
|---|---|
| Pause, private memory | 28 ms (1 GB), 32 ms (2 GB), 280 ms (3.5 GB, little free memory), 163 ms (4.5 GB) |
| Pause, mapped graphics memory | about 0.7 ms per MB of upload memory, 0.33 ms per MB of readback memory |
| Same with a full minidump | 2.35 s (1 GB); 8.6 s (0.9 GB + 256 MB upload memory) |
| Pause without a clone | 1.88 GB/s through C: (5.5 GB in 3.0 s), 0.39 GB/s straight to G: (5.0 GB in 12.9 s) |
| Pause, freezing and registers | under 1 ms |
| After the pause, until written | first write to each page costs about 4-5 us more |
| Memory promised for the clone | as much as the game's private memory |
| At the old address | 99.9 % and more of everything except write-combined graphics memory |
| Replay against live time | 5 rounds each, twice, on a busy PC: -14 to +4 % for functions over 1 us warm, -25 to +13 % cold |
| Recording one call | 12 us (the first, with two pointers) |

## Limits

- Not replayable: anything that waits for another thread, calls Windows or the graphics driver, or reads graphics memory.
  Upload memory exists as empty pages, so writing into it works and is compared; reading it is reported as a guess. Writing
  is faster offline than into real write-combined memory.
- A `syscall` instruction inside the exe itself would not be stopped.
- A live recorded call runs on the snapshot of the frame's start plus the bytes behind its pointers, so deeper data can be older
  than the call. Original and replacement still see the same state.
- Locks held by other threads at the snapshot's moment stop the replay ("another thread holds").
- After a Windows restart the system DLLs sit elsewhere; the replay handles that (tested by moving them in a snapshot). A few
  DLL pages of the snapshot may then be covered by this process's own.

## Tests

`cargo test --release --offline`, `cargo clippy --release --offline --all-targets -- -D warnings`. `tests/round_trip.rs` runs
target, snapshot, replay, comparison and harvest, about 10 s; it needs 60 GB free disk space like the real thing.
`--features dummy-gpu` gives `dummy.exe --gpu-mb N` mapped Direct3D 12 memory. `replay check-dummy SNAP TRUTH --seh` repeats the
checks by hand.
