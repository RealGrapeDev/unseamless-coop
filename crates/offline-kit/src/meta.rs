//! What a snapshot folder holds besides the memory itself: `snapshot.txt`, one line per item (pure).
//!
//! `memory.bin` is a sparse file of 64 KB slots. A 64 KB block of the game's address space that has any stored page
//! gets a slot; neighbouring blocks get neighbouring slots. So a page's place in the file and its address agree in
//! the low 16 bits, which is what mapping the file at the original address needs.

use std::fmt::Write as _;

pub const SLOT: u64 = 0x1_0000;
pub const VERSION: u32 = 1;

/// What happened to a run of committed pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// In `memory.bin`, exactly as at the frozen moment.
    Stored,
    /// Shared memory the copy does not inherit; read from the running game afterwards, so it may be newer.
    Late,
    /// Stack guard pages and pages without access: no content.
    Guard,
    /// Write-combined (graphics) memory, left out on purpose: reading it is very slow.
    WriteCombined,
    /// The system refused to read it.
    Unreadable,
}

impl State {
    pub const ALL: [(State, char, &'static str); 5] = [
        (State::Stored, 'S', "stored"),
        (State::Late, 'L', "shared memory, read after the pause"),
        (State::Guard, 'G', "guard or no-access pages"),
        (State::WriteCombined, 'W', "write-combined graphics memory, skipped"),
        (State::Unreadable, 'X', "unreadable"),
    ];
    pub fn letter(self) -> char {
        Self::ALL.iter().find(|a| a.0 == self).unwrap().1
    }
    pub fn text(self) -> &'static str {
        Self::ALL.iter().find(|a| a.0 == self).unwrap().2
    }
    fn parse(s: &str) -> Option<State> {
        Self::ALL.iter().find(|a| s.starts_with(a.1)).map(|a| a.0)
    }
    /// Whether the content is in the file.
    pub fn has_bytes(self) -> bool {
        matches!(self, State::Stored | State::Late)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub at: u64,
    pub size: u64,
    /// The page protection (PAGE_*), without the cache bits.
    pub protect: u32,
    /// MEM_IMAGE, MEM_MAPPED or MEM_PRIVATE.
    pub kind: u32,
    pub state: State,
    /// Place in `memory.bin` (only when the state has bytes).
    pub file: u64,
}

impl Region {
    pub fn end(&self) -> u64 {
        self.at + self.size
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Module {
    pub base: u64,
    pub size: u64,
    /// File name only; folders can hold the Windows user name.
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thread {
    pub id: u32,
    pub teb: u64,
    /// The engine's name for it, long numbers blanked.
    pub name: String,
    /// The CONTEXT structure (1232 bytes), empty when it could not be read.
    pub context: Vec<u8>,
}

/// Offsets into CONTEXT.
pub const CTX_MXCSR: usize = 0x34;
pub const CTX_RSP: usize = 0x98;
pub const CTX_RIP: usize = 0xF8;

impl Thread {
    pub fn u64_at(&self, at: usize) -> Option<u64> {
        Some(u64::from_le_bytes(self.context.get(at..at + 8)?.try_into().ok()?))
    }
    pub fn rip(&self) -> Option<u64> {
        self.u64_at(CTX_RIP)
    }
    pub fn rsp(&self) -> Option<u64> {
        self.u64_at(CTX_RSP)
    }
    pub fn mxcsr(&self) -> Option<u32> {
        Some(u32::from_le_bytes(self.context.get(CTX_MXCSR..CTX_MXCSR + 4)?.try_into().ok()?))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    pub exe_name: String,
    pub exe_sha256: String,
    pub exe_base: u64,
    pub exe_size: u64,
    /// The game's frame number at the boundary, 0 when no DLL took part.
    pub frame: u64,
    /// Which moment of the session this is (a number the DLL or the user chose).
    pub tag: u32,
    pub qpc: i64,
    pub qpc_frequency: i64,
    /// How long the process stood still.
    pub pause_us: u64,
    /// The thread at the frame boundary, 0 when unknown.
    pub main_thread: u32,
    pub file_size: u64,
    pub modules: Vec<Module>,
    pub threads: Vec<Thread>,
    /// Sorted by address, not overlapping.
    pub regions: Vec<Region>,
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s == "-" {
        return Some(vec![]);
    }
    (s.len().is_multiple_of(2)).then_some(())?;
    (0..s.len() / 2).map(|i| u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()).collect()
}

fn h(s: &str) -> Option<u64> {
    u64::from_str_radix(s, 16).ok()
}

impl Meta {
    pub fn encode(&self) -> String {
        let mut s = String::new();
        let _ = writeln!(s, "offline-kit {VERSION}");
        let _ = writeln!(s, "exe {:x} {:x} {} {}", self.exe_base, self.exe_size, self.exe_sha256, self.exe_name);
        let _ = writeln!(
            s,
            "moment frame={} tag={} qpc={} freq={} pause_us={} main_thread={} file_size={}",
            self.frame, self.tag, self.qpc, self.qpc_frequency, self.pause_us, self.main_thread, self.file_size
        );
        for m in &self.modules {
            let _ = writeln!(s, "m {:x} {:x} {}", m.base, m.size, m.name);
        }
        for t in &self.threads {
            let c = if t.context.is_empty() { "-".into() } else { hex(&t.context) };
            let _ = writeln!(s, "t {} {:x} {c} {}", t.id, t.teb, t.name);
        }
        for r in &self.regions {
            let _ = writeln!(s, "r {:x} {:x} {:x} {:x} {} {:x}", r.at, r.size, r.protect, r.kind, r.state.letter(), r.file);
        }
        s.push_str("end\n");
        s
    }

    pub fn parse(text: &str) -> Result<Meta, String> {
        let mut m = Meta::default();
        let mut lines = text.lines().enumerate();
        if lines.next().map(|l| l.1) != Some(&format!("offline-kit {VERSION}")) {
            return Err("not a snapshot of this version".into());
        }
        let mut ended = false;
        for (n, line) in lines {
            let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
            let ok = match kind {
                "exe" => (|| {
                    let mut p = rest.splitn(4, ' ');
                    m.exe_base = h(p.next()?)?;
                    m.exe_size = h(p.next()?)?;
                    m.exe_sha256 = p.next()?.into();
                    m.exe_name = p.next()?.into();
                    Some(())
                })(),
                "moment" => (|| {
                    for part in rest.split(' ') {
                        let (k, v) = part.split_once('=')?;
                        match k {
                            "frame" => m.frame = v.parse().ok()?,
                            "tag" => m.tag = v.parse().ok()?,
                            "qpc" => m.qpc = v.parse().ok()?,
                            "freq" => m.qpc_frequency = v.parse().ok()?,
                            "pause_us" => m.pause_us = v.parse().ok()?,
                            "main_thread" => m.main_thread = v.parse().ok()?,
                            "file_size" => m.file_size = v.parse().ok()?,
                            _ => {}
                        }
                    }
                    Some(())
                })(),
                "m" => (|| {
                    let mut p = rest.splitn(3, ' ');
                    m.modules.push(Module { base: h(p.next()?)?, size: h(p.next()?)?, name: p.next()?.into() });
                    Some(())
                })(),
                "t" => (|| {
                    let mut p = rest.splitn(4, ' ');
                    m.threads.push(Thread {
                        id: p.next()?.parse().ok()?,
                        teb: h(p.next()?)?,
                        context: unhex(p.next()?)?,
                        name: p.next().unwrap_or("").into(),
                    });
                    Some(())
                })(),
                "r" => (|| {
                    let mut p = rest.split(' ');
                    let mut next = || p.next();
                    m.regions.push(Region {
                        at: h(next()?)?,
                        size: h(next()?)?,
                        protect: h(next()?)? as u32,
                        kind: h(next()?)? as u32,
                        state: State::parse(next()?)?,
                        file: h(next()?)?,
                    });
                    Some(())
                })(),
                "end" => {
                    ended = true;
                    Some(())
                }
                _ => None,
            };
            ok.ok_or_else(|| format!("line {} is damaged", n + 1))?;
        }
        if !ended {
            return Err("the snapshot was not finished".into());
        }
        if !m.regions.windows(2).all(|w| w[0].end() <= w[1].at) {
            return Err("the regions are not in order".into());
        }
        Ok(m)
    }

    /// The region that holds an address.
    pub fn region(&self, at: u64) -> Option<&Region> {
        let i = self.regions.partition_point(|r| r.end() <= at);
        self.regions.get(i).filter(|r| r.at <= at)
    }

    pub fn module_at(&self, at: u64) -> Option<&Module> {
        self.modules.iter().find(|m| at >= m.base && at < m.base + m.size)
    }

    /// Turns an address from the notes (exe at 0x140000000) into the snapshot's; others stay as they are.
    pub fn from_notes(&self, va: u64) -> u64 {
        let p = crate::PREFERRED_BASE;
        if va >= p && va < p + self.exe_size { va - p + self.exe_base } else { va }
    }

    /// The other way round, for printing.
    pub fn to_notes(&self, at: u64) -> u64 {
        if at >= self.exe_base && at < self.exe_base + self.exe_size { at - self.exe_base + crate::PREFERRED_BASE } else { at }
    }

    /// An address as a reader wants it: exe addresses as in the notes, others with their module.
    pub fn name(&self, at: u64) -> String {
        if at >= self.exe_base && at < self.exe_base + self.exe_size {
            return format!("{:#x}", self.to_notes(at));
        }
        match self.module_at(at) {
            Some(m) => format!("{}+{:#x}", m.name, at - m.base),
            None => format!("{at:#x}"),
        }
    }
}

/// Gives every region with bytes its place in the file. Returns the file's size.
pub fn lay_out(regions: &mut [Region]) -> u64 {
    let mut last = u64::MAX;
    let mut slots = 0u64;
    for r in regions.iter_mut().filter(|r| r.state.has_bytes()) {
        let first = r.at / SLOT;
        if first != last {
            slots += 1;
        }
        r.file = (slots - 1) * SLOT + r.at % SLOT;
        last = (r.end() - 1) / SLOT;
        slots += last - first;
    }
    slots * SLOT
}

/// One stretch of the address space that is mapped from the file in one piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub at: u64,
    pub size: u64,
    pub file: u64,
    /// Holds code. Such stretches are mapped apart, because only they need the right to run.
    pub code: bool,
}

/// The stretches to map: whole 64 KB blocks, neighbours of the same kind joined.
pub fn spans(regions: &[Region]) -> Vec<Span> {
    let mut out: Vec<Span> = vec![];
    for r in regions.iter().filter(|r| r.state.has_bytes()) {
        let code = r.protect & 0xF0 != 0;
        let (mut at, end) = (r.at / SLOT * SLOT, r.end().div_ceil(SLOT) * SLOT);
        let mut file = r.file / SLOT * SLOT;
        // The first block may be shared with the region before; it holds code if either does.
        if let Some(s) = out.last_mut()
            && s.at + s.size > at
        {
            if code && !s.code {
                s.size -= SLOT;
                let block = Span { at: s.at + s.size, size: SLOT, file: s.file + s.size, code: true };
                if s.size == 0 {
                    *s = block;
                } else {
                    out.push(block);
                }
            }
            (at, file) = (at + SLOT, file + SLOT);
        }
        if at >= end {
            continue;
        }
        match out.last_mut() {
            Some(s) if s.code == code && at == s.at + s.size && file - s.file == at - s.at => s.size = end - s.at,
            _ => out.push(Span { at, size: end - at, file, code }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(at: u64, size: u64, state: State) -> Region {
        Region { at, size, protect: 4, kind: 0x20000, state, file: 0 }
    }

    #[test]
    fn the_file_places_agree_with_the_addresses_in_the_low_16_bits() {
        let mut r = vec![
            region(0x10000, 0x1000, State::Stored),
            region(0x12000, 0x3000, State::Stored),
            region(0x18000, 0x1000, State::Guard),
            region(0x20000, 0x25000, State::Stored),
            region(0x45000, 0x1000, State::Late),
            region(0x90000, 0x1000, State::Stored),
        ];
        assert_eq!(lay_out(&mut r), 0x50000);
        assert_eq!(r.iter().map(|r| r.file).collect::<Vec<_>>(), [0, 0x2000, 0, 0x10000, 0x35000, 0x40000]);
        assert_eq!(
            spans(&r),
            [Span { at: 0x10000, size: 0x40000, file: 0, code: false }, Span { at: 0x90000, size: 0x10000, file: 0x40000, code: false }]
        );
        r[1].protect = 0x20;
        r[5].protect = 0x20;
        let got: Vec<_> = spans(&r).iter().map(|s| (s.at, s.size, s.file, s.code)).collect();
        assert_eq!(got, [(0x10000, 0x10000, 0, true), (0x20000, 0x30000, 0x10000, false), (0x90000, 0x10000, 0x40000, true)]);
    }

    #[test]
    fn a_snapshot_description_survives_a_round_trip() {
        let mut m = Meta {
            exe_name: "some game.exe".into(),
            exe_sha256: "ab".repeat(32),
            exe_base: 0x7ff6_0000_0000,
            exe_size: 0x5dfd600,
            frame: 7,
            tag: 2,
            qpc: 123,
            qpc_frequency: 10_000_000,
            pause_us: 4567,
            main_thread: 44,
            file_size: 0x10000,
            modules: vec![Module { base: 0x7ff6_0000_0000, size: 0x5dfd600, name: "some game.exe".into() }],
            threads: vec![
                Thread { id: 44, teb: 0x1000, name: "Main Thread".into(), context: vec![1, 2, 255] },
                Thread { id: 45, teb: 0, name: String::new(), context: vec![] },
            ],
            regions: vec![region(0x10000, 0x1000, State::Stored), region(0x30000, 0x1000, State::WriteCombined)],
        };
        assert_eq!(Meta::parse(&m.encode()), Ok(m.clone()));
        assert_eq!(m.from_notes(0x1_4000_1234), 0x7ff6_0000_1234);
        assert_eq!(m.to_notes(0x7ff6_0000_1234), 0x1_4000_1234);
        assert!(m.region(0x10fff).is_some() && m.region(0x11000).is_none());
        m.regions.reverse();
        assert!(Meta::parse(&m.encode()).is_err());
        assert!(Meta::parse(m.encode().trim_end_matches("end\n")).is_err());
    }
}
