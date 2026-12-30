//! What to log per frame so that two sessions can be compared at equal places (pure).
//!
//! The DLL fills one [`Frame`] per frame from memory it reads anyway; nothing here moves the player. A file is a text
//! header (settings, one `key=value` per line, then an empty line) and 56 bytes per frame: 48 MB an hour at 240 fps.

use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    pub frame: u32,
    /// Milliseconds since the log began.
    pub time_ms: u32,
    /// The frame without the limiter's wait, and the simulation's part of it, in microseconds.
    pub work_us: u32,
    pub sim_us: u32,
    pub camera: [f32; 3],
    /// The camera's forward direction, unit length times 32767.
    pub look: [i16; 3],
    /// The player inside its map block.
    pub player: [f32; 3],
    /// Map block id.
    pub area: u32,
    /// Minute of the game's day.
    pub clock: u16,
    pub weather: u8,
    /// See the FLAG constants. Only frames with 0 are compared.
    pub flags: u8,
    /// Living enemies the game updates every frame, and all loaded characters (255 = more).
    pub near: u8,
    pub loaded: u8,
}

pub const FLAG_MENU: u8 = 1;
pub const FLAG_LOADING: u8 = 2;
pub const FLAG_CUTSCENE: u8 = 4;
/// A snapshot, a recording or another heavy tool was active.
pub const FLAG_DISTURBED: u8 = 8;

pub const SIZE: usize = 56;

impl Frame {
    pub fn encode(&self) -> [u8; SIZE] {
        let mut out = [0; SIZE];
        let mut at = 0;
        let mut put = |b: &[u8]| {
            out[at..at + b.len()].copy_from_slice(b);
            at += b.len();
        };
        for v in [self.frame, self.time_ms, self.work_us, self.sim_us, self.area] {
            put(&v.to_le_bytes());
        }
        for v in self.camera.iter().chain(&self.player) {
            put(&v.to_le_bytes());
        }
        for v in self.look {
            put(&v.to_le_bytes());
        }
        put(&self.clock.to_le_bytes());
        put(&[self.weather, self.flags, self.near, self.loaded]);
        out
    }

    pub fn decode(b: &[u8; SIZE]) -> Frame {
        let u = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let f = |i: usize| f32::from_bits(u(i));
        let s = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        Frame {
            frame: u(0),
            time_ms: u(4),
            work_us: u(8),
            sim_us: u(12),
            area: u(16),
            camera: [f(20), f(24), f(28)],
            player: [f(32), f(36), f(40)],
            look: [s(44) as i16, s(46) as i16, s(48) as i16],
            clock: s(50),
            weather: b[52],
            flags: b[53],
            near: b[54],
            loaded: b[55],
        }
    }
}

/// The header: everything that must be equal for a fair comparison (exe hash, DLL build, resolution, each graphics
/// setting, ERSS settings, frame limit).
pub fn header(settings: &[(&str, String)]) -> String {
    let mut s = String::from("offline-kit frames 1\n");
    for (k, v) in settings {
        s.push_str(&format!("{k}={}\n", v.replace(['\n', '\r'], " ")));
    }
    s.push('\n');
    s
}

/// Splits a file into settings and frames; a torn last frame is dropped.
pub fn parse(file: &[u8]) -> Option<(BTreeMap<String, String>, Vec<Frame>)> {
    let end = file.windows(2).position(|w| w == b"\n\n")?;
    let text = std::str::from_utf8(&file[..end]).ok()?;
    let mut lines = text.lines();
    (lines.next()? == "offline-kit frames 1").then_some(())?;
    let settings = lines.filter_map(|l| l.split_once('=')).map(|(k, v)| (k.into(), v.into())).collect();
    let frames = file[end + 2..].as_chunks::<SIZE>().0.iter().map(Frame::decode).collect();
    Some((settings, frames))
}

/// Frames that should cost the same: same 4 m square, same view (45 degree steps, three heights), same three hours of the
/// day, weather and rough number of characters.
type Place = (u32, i32, i32, i32, i32, u16, u8, u8);

fn place(f: &Frame) -> Option<Place> {
    if f.flags != 0 {
        return None;
    }
    let cell = |v: f32| (v / 4.0).floor() as i32;
    let yaw = f32::from(f.look[0]).atan2(f32::from(f.look[2])).to_degrees();
    let yaw = ((yaw + 382.5) / 45.0).floor() as i32 % 8;
    let pitch = if f.look[1] > 8000 { 1 } else { -i32::from(f.look[1] < -16000) };
    Some((f.area, cell(f.player[0]), cell(f.player[2]), yaw, pitch, f.clock / 180, f.weather, f.near / 4))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Comparison {
    /// Places with at least 30 frames in both sessions, and the frames behind them (the smaller count of the two).
    pub places: usize,
    pub frames: usize,
    /// Median work per frame over those places, weighted by frames, in microseconds.
    pub before_us: f64,
    pub after_us: f64,
}

/// Compares two sessions only where both were in the same situation.
pub fn compare(before: &[Frame], after: &[Frame]) -> Comparison {
    let group = |frames: &[Frame]| {
        let mut m: BTreeMap<Place, Vec<u32>> = BTreeMap::new();
        for f in frames {
            if let Some(p) = place(f) {
                m.entry(p).or_default().push(f.work_us);
            }
        }
        m
    };
    let (a, mut b) = (group(before), group(after));
    let mut c = Comparison::default();
    for (p, mut x) in a {
        let Some(mut y) = b.remove(&p) else { continue };
        let n = x.len().min(y.len());
        if n < 30 {
            continue;
        }
        x.sort_unstable();
        y.sort_unstable();
        c.places += 1;
        c.frames += n;
        c.before_us += f64::from(x[x.len() / 2]) * n as f64;
        c.after_us += f64::from(y[y.len() / 2]) * n as f64;
    }
    if c.frames > 0 {
        c.before_us /= c.frames as f64;
        c.after_us /= c.frames as f64;
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(x: f32, work: u32) -> Frame {
        Frame {
            work_us: work,
            player: [x, 1.5, -3.0],
            look: [0, 0, 32767],
            area: 60,
            clock: 700,
            near: 5,
            loaded: 40,
            ..Default::default()
        }
    }

    #[test]
    fn a_log_survives_a_round_trip() {
        let f =
            Frame { frame: 9, time_ms: 1, sim_us: 4, camera: [1.0, -2.0, 3.5], look: [-1, 2, -3], weather: 3, flags: 1, ..frame(2.0, 7) };
        let mut file = header(&[("resolution", "2560x1440".into()), ("note", "a\nb".into())]).into_bytes();
        file.extend(f.encode());
        file.extend([1, 2, 3]);
        let (settings, frames) = parse(&file).unwrap();
        assert_eq!((settings["resolution"].as_str(), settings["note"].as_str()), ("2560x1440", "a b"));
        assert_eq!(frames, [f]);
    }

    #[test]
    fn only_equal_places_are_compared() {
        let mut a: Vec<_> = (0..100).map(|_| frame(1.0, 9000)).collect();
        a.extend((0..100).map(|_| frame(50.0, 20_000))); // only visited before
        let mut b: Vec<_> = (0..60).map(|_| frame(3.0, 8000)).collect();
        b.extend((0..100).map(|_| Frame { flags: FLAG_MENU, ..frame(3.0, 1000) }));
        assert_eq!(compare(&a, &b), Comparison { places: 1, frames: 60, before_us: 9000.0, after_us: 8000.0 });
        assert_eq!(compare(&a, &[]), Comparison::default());
    }
}
