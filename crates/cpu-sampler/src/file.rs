//! The output file: blocks of { header, payload }. Layout (all little-endian, 32-byte block header):
//!
//! `"CPUS"`, kind u16, version u16, payload length u32, record count u32, base time u64 (QPC), base frame u32, FNV-1a of
//! the payload u32. A reader stops at the first block that does not check out, so a killed game loses only the end.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

pub const VERSION: u16 = 1;

/// Block kinds. `Json` blocks hold one JSON object (header, module, thread, census, stats, end), the others records.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u16)]
pub enum Kind {
    Json = 1,
    /// [`Sample`], 20 bytes each.
    Samples = 2,
    /// Call tree nodes, 12 bytes each: parent node u32, offset u32, module u32. Numbered in file order from 1.
    Nodes = 3,
    /// Finished frames, 12 bytes each: start (100 ns after the base time) u32, length (100 ns) u32, number and flags u32.
    Frames = 4,
}

/// One visit to a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    /// The instruction pointer as an offset into its module (for `WAIT` without a stack: the wait's first argument).
    pub offset: u32,
    /// Call tree node of the caller, 24 bits (for `WAIT` without a stack: the system call number).
    pub node: u32,
    pub flags: u8,
    /// 100 ns after the block's base time.
    pub time: u32,
    pub frame: u32,
    pub phase: u16,
    /// The thread's time this sample stands for, in 4 us.
    pub weight: u16,
    pub thread: u8,
    pub module: u8,
}

pub mod flag {
    /// The frame turned out slow.
    pub const SLOW: u8 = 1;
    /// The thread was blocked in a system call.
    pub const WAIT: u8 = 2;
    /// The chain ends before the thread's start: too deep for the copied window.
    pub const CUT: u8 = 4;
    /// The chain ends at code that cannot be unwound.
    pub const LOST: u8 = 8;
    /// Only the time and the phase are known: somebody else had the loader lock or had suspended the thread, or the
    /// frame's budget was used up.
    pub const BLIND: u8 = 16;
}

/// Frame record flags, above the 30-bit frame number.
pub const FRAME_SLOW: u32 = 1 << 31;
/// The sampler was active for the whole frame.
pub const FRAME_COVERED: u32 = 1 << 30;

impl Sample {
    pub fn bytes(&self, base_frame: u32) -> [u8; 20] {
        let mut b = [0; 20];
        b[0..4].copy_from_slice(&self.offset.to_le_bytes());
        b[4..8].copy_from_slice(&(self.node & 0xff_ffff | u32::from(self.flags) << 24).to_le_bytes());
        b[8..12].copy_from_slice(&self.time.to_le_bytes());
        b[12..14].copy_from_slice(&(self.frame.wrapping_sub(base_frame).min(0xffff) as u16).to_le_bytes());
        b[14..16].copy_from_slice(&self.phase.to_le_bytes());
        b[16..18].copy_from_slice(&self.weight.to_le_bytes());
        b[18] = self.thread;
        b[19] = self.module;
        b
    }
}

pub struct Out {
    file: File,
    pub written: u64,
    pub limit: u64,
    pub failed: bool,
}

/// Room kept free for the closing blocks.
pub const RESERVE: u64 = 64 << 10;

impl Out {
    /// Never overwrites: an existing file is an error.
    pub fn create(path: &Path, limit: u64) -> io::Result<Self> {
        Ok(Out { file: OpenOptions::new().write(true).create_new(true).open(path)?, written: 0, limit, failed: false })
    }

    /// Whether a block of this size still fits (`last`: may use the reserve).
    pub fn fits(&self, len: usize, last: bool) -> bool {
        !self.failed && self.written + 32 + len as u64 + if last { 0 } else { RESERVE } <= self.limit
    }

    /// `block` starts with 32 free bytes for the header, so header and payload go out in one write.
    pub fn block(&mut self, kind: Kind, count: u32, time: i64, frame: u32, block: &mut [u8], last: bool) -> bool {
        let len = block.len() - 32;
        if !self.fits(len, last) {
            return false;
        }
        let sum = block[32..].iter().fold(0x811c_9dc5u32, |h, &b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
        block[0..4].copy_from_slice(b"CPUS");
        block[4..6].copy_from_slice(&(kind as u16).to_le_bytes());
        block[6..8].copy_from_slice(&VERSION.to_le_bytes());
        block[8..12].copy_from_slice(&(len as u32).to_le_bytes());
        block[12..16].copy_from_slice(&count.to_le_bytes());
        block[16..24].copy_from_slice(&time.to_le_bytes());
        block[24..28].copy_from_slice(&frame.to_le_bytes());
        block[28..32].copy_from_slice(&sum.to_le_bytes());
        self.failed |= self.file.write_all(block).is_err();
        self.written += block.len() as u64;
        !self.failed
    }

    pub fn json(&mut self, time: i64, text: &str, last: bool) -> bool {
        let mut b = Vec::with_capacity(32 + text.len());
        b.resize(32, 0);
        b.extend_from_slice(text.as_bytes());
        self.block(Kind::Json, 1, time, 0, &mut b, last)
    }
}

/// A JSON string literal.
pub fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => o.extend(['\\', c]),
            c if (c as u32) < 32 => o.push(' '),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sample_keeps_its_fields_apart() {
        let s = Sample {
            offset: 0x0102_0304,
            node: 0xab_cdef,
            flags: flag::SLOW | flag::BLIND,
            time: 7,
            frame: 105,
            phase: 0x99,
            weight: 250,
            thread: 3,
            module: 9,
        };
        let b = s.bytes(100);
        assert_eq!(b, [4, 3, 2, 1, 0xef, 0xcd, 0xab, 17, 7, 0, 0, 0, 5, 0, 0x99, 0, 250, 0, 3, 9]);
    }

    #[test]
    fn the_size_limit_holds_and_an_existing_file_is_never_touched() {
        let p = std::env::temp_dir().join(format!("cpu-sampler-test-{}-{}", std::process::id(), crate::os::now()));
        let mut o = Out::create(&p, RESERVE + 200).unwrap();
        assert!(Out::create(&p, 1).is_err());
        assert!(o.block(Kind::Samples, 0, 0, 0, &mut [0; 132], false));
        assert!(!o.block(Kind::Samples, 0, 0, 0, &mut [0; 132], false));
        assert!(o.json(0, "{}", true));
        assert!(std::fs::metadata(&p).unwrap().len() == o.written && o.written <= o.limit);
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn json_text_is_escaped() {
        assert_eq!(quote("a\"b\\c\n"), r#""a\"b\\c ""#);
    }
}
