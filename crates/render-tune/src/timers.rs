//! The times inside a step that no probe can see (pure part): which calls of the game are timed, what one frame leaves
//! for each, and the recording chunks the game times itself.
//!
//! A timed call goes through a small function of ours that reads the clock, runs the game's own function with the same
//! arguments, reads the clock again and adds the difference up (`game/timers.rs`). Nothing else changes. The engine
//! records most of the picture on its render thread while the next frame's simulation runs, so three waits of the main
//! thread say what holds a frame back: for that recording (`sync73`), for the render thread (`begin wait`) and for the
//! graphics card (`gpu wait`).

use crate::sites::{Call, call};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timer {
    /// The main thread waits in step 73 for the recording of the frame before.
    Sync73 = 0,
    /// The main thread waits for the render thread to be done with the frame before. In the game's default mode that
    /// happens in the first thing of the DrawBegin step, its present function, just before the swap chain is told; the
    /// call at the frame's start comes after it and finds the render thread idle.
    BeginWait,
    /// The main thread waits at the frame's end for the graphics card.
    GpuWait,
    /// The frame limiter's function (its waiting and the little work around it).
    Limiter,
    /// The game's own present function (not DXGI's; that one is called inside).
    Present,
    /// The whole frame start of the graphics system, wait included.
    Begin,
    /// The whole frame end, wait included.
    End,
    /// The scene's set-up, culling and the main thread's share of the recording.
    Scene,
    /// The render thread's recording and hand-over; it overlaps the next frame's simulation.
    Deferred,
    /// The ray-tracing lists: skinning and shape updates, recorded on up to 12 threads.
    RtLists,
    /// Textures created with their data: each waits for its own copy to finish.
    Textures,
}

pub const TIMERS: usize = 11;

/// Every timed call. How each was found: the call's bytes and its target's only callers, 2.7.2.0 (static). None of the
/// functions takes a floating point argument, and no caller relies on a register its call may change.
pub const CALLS: [(Timer, Call); 18] = [
    (Timer::Sync73, call("wait for the recording", 0x1_41A0_C550, 0x1_41AF_4E40)),
    (Timer::BeginWait, call("wait for the render thread", 0x1_419E_92AA, 0x1_41AF_6A50)),
    (Timer::BeginWait, call("wait for the render thread before present", 0x1_41AF_682A, 0x1_41AF_6A50)),
    (Timer::GpuWait, call("wait for the graphics card", 0x1_419E_9C96, 0x1_419E_FE60)),
    (Timer::Limiter, call("frame limiter 1", 0x1_40DE_CA37, 0x1_40E8_5F20)),
    (Timer::Limiter, call("frame limiter 2", SHUTDOWN_LIMITER, 0x1_40E8_5F20)),
    (Timer::Limiter, call("frame limiter 3", 0x1_40DE_DA2F, 0x1_40E8_5F20)),
    (Timer::Present, call("present", 0x1_419E_DD63, 0x1_41AF_E250)),
    (Timer::Begin, call("frame begin", 0x1_40B1_A958, 0x1_419E_8EE0)),
    (Timer::End, call("frame end", 0x1_40B1_AC43, 0x1_419E_99B0)),
    (Timer::Scene, call("scene", 0x1_40CC_9FE1, 0x1_41AD_BFC0)),
    (Timer::Deferred, call("deferred recording", 0x1_41AF_69AB, 0x1_419E_E390)),
    (Timer::RtLists, call("ray-tracing lists", 0x1_40CC_E95E, 0x1_41AB_1BD0)),
    (Timer::Textures, call("texture creation 1", 0x1_41E8_9C71, 0x1_41E9_3FD0)),
    (Timer::Textures, call("texture creation 2", 0x1_41E9_9829, 0x1_41E9_3FD0)),
    (Timer::Textures, call("texture creation 3", 0x1_41E9_A011, 0x1_41E9_3FD0)),
    (Timer::Textures, call("texture creation 4", 0x1_41E9_CA1C, 0x1_41E9_3FD0)),
    (Timer::Textures, call("texture creation 5", 0x1_41EA_1CF5, 0x1_41E9_3FD0)),
];

/// The frame limiter's call inside the shutdown loop 0x140DED4B0: the first sign that the game is ending.
pub const SHUTDOWN_LIMITER: u64 = 0x1_40DE_D557;

/// What one frame leaves for one timer, in performance counter ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Taken {
    pub ticks: u32,
    /// The part of it on the main thread, and the longest single call.
    pub main: u32,
    pub longest: u32,
    pub calls: u32,
    /// When the last call returned: ticks after the frame's start + 1 (0: not in this frame).
    pub end: u32,
}

pub type All = [Taken; TIMERS];

/// The recording chunks: the game cuts the picture into up to 107 pieces and stores each one's recording time.
pub const CHUNKS: usize = 107;
pub const CHUNK_ROWS: usize = 43;
pub const CHUNK_ROW: usize = 0x24;

/// Who records a chunk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Half {
    #[default]
    Unknown,
    /// Now, on the main thread and its helpers.
    Now,
    /// Later, on the render thread and its helpers.
    Later,
}

/// Per chunk who records it, from the game's own table (43 rows; +8 chunks, +0xC their maximum or 0, +0x20 who, +0x21
/// the first chunk's number, filled in at run time). `None` when the table is not filled in or is not the one we know.
pub fn chunk_halves(table: &[u8]) -> Option<[Half; CHUNKS]> {
    let mut out = [Half::Unknown; CHUNKS];
    let mut next = 0usize;
    for row in table.as_chunks::<CHUNK_ROW>().0.iter().take(CHUNK_ROWS) {
        let word = |o: usize| u32::from_le_bytes([row[o], row[o + 1], row[o + 2], row[o + 3]]) as usize;
        let count = if word(0xC) != 0 { word(0xC) } else { word(8) };
        let half = match row[0x20] {
            2 => Half::Now,
            4 => Half::Later,
            _ => return None,
        };
        if row[0x21] as usize != next {
            return None;
        }
        out.get_mut(next..next.checked_add(count)?)?.fill(half);
        next += count;
    }
    (next == CHUNKS).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sites::in_one_line;

    #[test]
    fn every_timer_has_a_call_and_every_call_can_be_replaced_at_once() {
        for t in 0..TIMERS {
            assert!(CALLS.iter().any(|(k, _)| *k as usize == t), "{t}");
        }
        assert_eq!(Timer::Textures as usize, TIMERS - 1);
        for (_, c) in CALLS {
            assert!(in_one_line(c.at), "{}", c.name);
        }
        // The one the plan gives the bytes of.
        assert_eq!(CALLS[0].1.bytes(), [0xE8, 0xEB, 0x88, 0x0E, 0x00]);
        assert_eq!(CALLS[1].1.bytes(), [0xE8, 0xA1, 0xD7, 0x10, 0x00]);
        assert_eq!(CALLS[2].1.bytes(), [0xE8, 0x21, 0x02, 0x00, 0x00]);
        assert_eq!(CALLS[12].1.bytes(), [0xE8, 0x6D, 0x32, 0xDE, 0x00]);
    }

    fn table(filled: bool) -> Vec<u8> {
        // 43 rows that add up to 107 chunks.
        let mut t = vec![0u8; CHUNK_ROWS * CHUNK_ROW];
        let mut next = 0u8;
        for (i, row) in t.as_chunks_mut::<CHUNK_ROW>().0.iter_mut().enumerate() {
            row[8] = if i == 0 { 1 } else { 2 };
            if i == 1 {
                row[0xC] = 24;
            }
            let n = if row[0xC] != 0 { row[0xC] } else { row[8] };
            row[0x20] = if i < 10 { 4 } else { 2 };
            row[0x21] = if filled { next } else { 0 };
            next += n;
        }
        assert_eq!(next as usize, CHUNKS);
        t
    }

    #[test]
    fn the_chunk_table_is_taken_only_when_it_adds_up() {
        let halves = chunk_halves(&table(true)).unwrap();
        assert_eq!(halves.iter().filter(|h| **h == Half::Unknown).count(), 0);
        assert_eq!((halves[0], halves[106]), (Half::Later, Half::Now));
        assert_eq!(chunk_halves(&table(false)), None, "the numbers are not filled in yet");
        let mut t = table(true);
        t[0x20] = 7;
        assert_eq!(chunk_halves(&t), None);
        assert_eq!(chunk_halves(&t[..100]), None);
    }
}
