//! What a slow frame was probably waiting for (pure). A guess from what stood out in that frame, never a proof: the
//! line says "likely".

use crate::frame::{BORDERS, Counters, Frame, PARTS, Part};
use crate::stats::Typical;

/// The usual frame, per part.
#[derive(Clone, Debug, Default)]
pub struct Usual {
    pub period: Typical,
    pub wait: Typical,
    pub mods: Typical,
    pub parts: [Typical; PARTS],
}

impl Usual {
    pub fn add(&mut self, f: &Frame) {
        self.period.add(f.period);
        self.wait.add(f.wait);
        self.mods.add(f.mods);
        for (t, ms) in self.parts.iter_mut().zip(f.parts) {
            t.add(ms);
        }
    }
}

/// A frame is slow when it took half again as long as usual and at least 5 ms longer.
pub fn is_slow(f: &Frame, usual: &Usual) -> bool {
    let typical = usual.period.get();
    usual.period.ready() && f.period > typical * 1.5 && f.period > typical + 5.0
}

/// What the game's counters did during the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Moves {
    pub pipelines: u32,
    /// New video memory blocks, and their size together.
    pub blocks: u32,
    pub block_mb: u32,
    /// A stored far shadow was being redrawn.
    pub shadow: bool,
}

pub fn moves(before: &Counters, now: &Counters) -> Moves {
    let mut m = Moves::default();
    if before.graphics && now.graphics {
        m.pipelines = now.pso_built.wrapping_sub(before.pso_built).min(10_000);
        for ((n, before), mb) in now.blocks.iter().zip(before.blocks).zip(now.block_mb) {
            let new = n.saturating_sub(before) as u32;
            m.blocks += new;
            m.block_mb += new * mb as u32;
        }
    }
    m.shadow = now.shadows && now.shadow_work >= 0;
    m
}

/// The likely causes, the strongest first. `step` is the main-thread step that took longest over its usual time.
pub fn likely(f: &Frame, usual: &Usual, m: &Moves, step: Option<(&str, f32)>) -> String {
    let extra = f.period - usual.period.get();
    let mut over: Vec<(String, f32)> = vec![
        ("the wait before the frame (frame limiter, window or Steam)".into(), f.wait - usual.wait.get()),
        ("a mod's task at the frame's start".into(), f.mods - usual.mods.get() - f.own),
        ("our own timing code".into(), f.own),
    ];
    for (part, name, _) in BORDERS {
        let ms = f.part(part) - usual.parts[part as usize].get();
        let what = match part {
            Part::Submit => "the graphics card was behind".into(),
            Part::Present => "Present or the submit thread".into(),
            Part::Files => "the file step (streaming, deletes)".into(),
            Part::Scene => "recording the picture".into(),
            _ => format!("simulation, {name}"),
        };
        over.push((what, ms));
    }
    over.sort_by(|a, b| b.1.total_cmp(&a.1));
    // What explains at least a quarter of the extra time, three at most.
    let mut named: Vec<String> =
        over.iter().take(3).filter(|(_, ms)| *ms >= extra * 0.25 && *ms > 0.5).map(|(what, ms)| format!("{what} +{ms:.1}")).collect();
    if named.is_empty() {
        named.push("spread over many parts".into());
    }
    if let Some((name, ms)) = step.filter(|(_, ms)| *ms >= extra * 0.25) {
        named.push(format!("step {name} +{ms:.1}"));
    }
    if m.blocks > 0 {
        named.push(format!("{} new video memory block(s), {} MB", m.blocks, m.block_mb));
    }
    if m.pipelines > 0 {
        named.push(format!("{} pipeline(s) built", m.pipelines));
    }
    if m.shadow {
        named.push("a far shadow being redrawn".into());
    }
    named.join("; ")
}

/// What holds the frame rate, from a window's typical numbers: the limiter's wait, the share of frames in which the
/// card was still busy with the frame before, and the wait for it.
pub fn limited(wait: f32, gpu_behind: f32, gpu_wait: f32) -> &'static str {
    if wait > 1.0 {
        "limiter"
    } else if gpu_wait > 1.0 || gpu_behind > 0.5 {
        "graphics card"
    } else {
        "processor"
    }
}

/// The same question answered with the timed waits: where the next millisecond has to come from. All in ms, the usual
/// frame of a window.
pub fn wall(limiter: f32, sync73: f32, begin_wait: f32, gpu_wait: f32) -> &'static str {
    if limiter > 1.0 {
        "the frame limiter (nothing else counts while it waits)"
    } else if gpu_wait > 1.0 {
        "the graphics card"
    } else if sync73 > 0.5 || begin_wait > 0.5 {
        "recording the picture (fewer things to draw)"
    } else {
        "the simulation and the serial steps around the picture"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Frame {
        let mut f = Frame { period: 16.7, wait: 5.7, mods: 0.0, parts: [1.0; PARTS], ..Frame::default() };
        f.work = 11.0;
        f
    }

    fn usual() -> Usual {
        let mut u = Usual::default();
        for _ in 0..200 {
            u.add(&frame());
        }
        u
    }

    #[test]
    fn slow_needs_both_a_share_and_five_ms() {
        let u = usual();
        let at = |period: f32| Frame { period, ..frame() };
        assert!(!is_slow(&at(20.0), &u));
        assert!(!is_slow(&at(25.0), &u));
        assert!(is_slow(&at(26.0), &u));
        assert!(!is_slow(&at(100.0), &Usual::default()), "nothing to compare with yet");
    }

    #[test]
    fn the_part_that_grew_is_named_with_what_the_counters_did() {
        let u = usual();
        let mut f = frame();
        f.period += 20.0;
        f.parts[Part::Scene as usize] += 20.0;
        let text = likely(&f, &u, &Moves { pipelines: 2, ..Moves::default() }, Some(("AdhocDraw", 20.0)));
        assert!(text.starts_with("recording the picture +20.0"), "{text}");
        assert!(text.contains("2 pipeline(s) built") && text.contains("step AdhocDraw"), "{text}");
        assert!(!text.contains("graphics card"));
        let mut f = frame();
        f.period += 24.0;
        f.parts[Part::Submit as usize] += 24.0;
        assert!(likely(&f, &u, &Moves::default(), None).starts_with("the graphics card was behind +24.0"));
    }

    #[test]
    fn a_frame_without_a_culprit_says_so() {
        let u = usual();
        let mut f = frame();
        for p in &mut f.parts {
            *p += 1.0;
        }
        f.period += 11.0;
        assert_eq!(likely(&f, &u, &Moves::default(), None), "spread over many parts");
    }

    #[test]
    fn counters_are_compared_only_when_both_were_read() {
        let a = Counters { graphics: true, pso_built: 10, blocks: [1, 1, 2, 3], block_mb: [128, 128, 32, 256], ..Counters::default() };
        let b = Counters { graphics: true, pso_built: 12, blocks: [1, 2, 2, 5], shadows: true, shadow_work: 2, ..a };
        assert_eq!(moves(&a, &b), Moves { pipelines: 2, blocks: 3, block_mb: 128 + 512, shadow: true });
        assert_eq!(moves(&Counters::default(), &b), Moves { shadow: true, ..Moves::default() });
        assert_eq!(moves(&b, &a).blocks, 0, "freed blocks are no new ones");
    }

    #[test]
    fn the_timed_waits_name_the_wall() {
        assert!(wall(4.0, 2.0, 2.0, 2.0).contains("limiter"));
        assert!(wall(0.2, 2.0, 0.0, 1.5).contains("graphics card"));
        assert!(wall(0.2, 0.7, 0.0, 0.4).contains("recording"));
        assert!(wall(0.2, 0.1, 0.9, 0.4).contains("recording"));
        assert!(wall(0.2, 0.1, 0.1, 0.1).contains("simulation"));
    }

    #[test]
    fn the_limit_is_named() {
        assert_eq!(limited(4.0, 1.0, 5.0), "limiter");
        assert_eq!(limited(0.1, 0.9, 0.2), "graphics card");
        assert_eq!(limited(0.1, 0.1, 3.0), "graphics card");
        assert_eq!(limited(0.1, 0.1, 0.2), "processor");
    }
}
