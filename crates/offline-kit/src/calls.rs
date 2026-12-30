//! One call of a game function: registers, stack, and memory that differs from the snapshot. The same file format is
//! written by the in-game recorder, by the task walk and by harvesting (pure).

/// Integer registers in the processor's own numbering.
pub const RAX: usize = 0;
pub const RCX: usize = 1;
pub const RDX: usize = 2;
pub const RBX: usize = 3;
pub const RSP: usize = 4;
pub const RBP: usize = 5;
pub const RSI: usize = 6;
pub const RDI: usize = 7;
pub const R8: usize = 8;
pub const R9: usize = 9;

/// The registers at a function's first instruction.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Regs {
    /// rax rcx rdx rbx rsp rbp rsi rdi r8..r15.
    pub int: [u64; 16],
    pub xmm: [u128; 6],
    /// Rounding and denormal mode. 0: use the snapshot thread's.
    pub mxcsr: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Call {
    /// Free text: the function's name in the config, or the task it belongs to.
    pub name: String,
    /// Address in the snapshot's own terms (not the notes').
    pub function: u64,
    pub regs: Regs,
    /// Memory from rsp upwards: return address, 32 bytes of shadow space, then stack arguments. May be empty.
    pub stack: Vec<u8>,
    /// Memory that was different from the snapshot when the call was made.
    pub memory: Vec<(u64, Vec<u8>)>,
    pub thread: u32,
    pub frame: u64,
    /// Running number over all recorded calls.
    pub order: u64,
}

impl Call {
    /// A call with up to four integer arguments.
    pub fn simple(name: &str, function: u64, args: &[u64]) -> Call {
        let mut c = Call { name: name.into(), function, ..Default::default() };
        for (r, v) in [RCX, RDX, R8, R9].into_iter().zip(args) {
            c.regs.int[r] = *v;
        }
        if args.len() > 4 {
            c.stack = vec![0; 40];
            c.stack.extend(args[4..].iter().flat_map(|v| v.to_le_bytes()));
        }
        c
    }

    pub fn encode(&self, out: &mut Vec<u8>) {
        let start = out.len();
        out.extend([0; 4]);
        let name = &self.name.as_bytes()[..self.name.len().min(255)];
        out.push(name.len() as u8);
        out.extend(name);
        for v in [self.function, self.frame, self.order, u64::from(self.thread)].iter().chain(&self.regs.int) {
            out.extend(v.to_le_bytes());
        }
        for v in self.regs.xmm {
            out.extend(v.to_le_bytes());
        }
        out.extend(self.regs.mxcsr.to_le_bytes());
        out.extend((self.stack.len() as u32).to_le_bytes());
        out.extend(&self.stack);
        out.extend((self.memory.len() as u32).to_le_bytes());
        for (at, bytes) in &self.memory {
            out.extend(at.to_le_bytes());
            out.extend((bytes.len() as u32).to_le_bytes());
            out.extend(bytes);
        }
        let len = (out.len() - start - 4) as u32;
        out[start..start + 4].copy_from_slice(&len.to_le_bytes());
    }

    fn decode(mut b: &[u8]) -> Option<Call> {
        let b = &mut b;
        let n = take(b, 1)?[0] as usize;
        let mut c = Call { name: String::from_utf8_lossy(take(b, n)?).into_owned(), ..Default::default() };
        c.function = u64_of(b)?;
        c.frame = u64_of(b)?;
        c.order = u64_of(b)?;
        c.thread = u64_of(b)? as u32;
        for r in &mut c.regs.int {
            *r = u64_of(b)?;
        }
        for x in &mut c.regs.xmm {
            *x = u128::from_le_bytes(take(b, 16)?.try_into().ok()?);
        }
        c.regs.mxcsr = u32_of(b)?;
        let n = u32_of(b)? as usize;
        c.stack = take(b, n)?.to_vec();
        for _ in 0..u32_of(b)? {
            let at = u64_of(b)?;
            let n = u32_of(b)? as usize;
            c.memory.push((at, take(b, n)?.to_vec()));
        }
        Some(c)
    }
}

fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (a, rest) = b.split_at_checked(n)?;
    *b = rest;
    Some(a)
}
fn u64_of(b: &mut &[u8]) -> Option<u64> {
    Some(u64::from_le_bytes(take(b, 8)?.try_into().ok()?))
}
fn u32_of(b: &mut &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(take(b, 4)?.try_into().ok()?))
}

const MAGIC: &[u8; 8] = b"OKCALLS1";

/// A calls file: the exe's address in that process, then the calls.
pub fn encode(exe_base: u64, calls: &[Call]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend(exe_base.to_le_bytes());
    for c in calls {
        c.encode(&mut out);
    }
    out
}

/// Reads a calls file. A torn last record (the game was killed) is dropped.
pub fn decode(file: &[u8]) -> Option<(u64, Vec<Call>)> {
    let mut b = file.strip_prefix(MAGIC)?;
    let base = u64_of(&mut b)?;
    let mut calls = vec![];
    while let Some(n) = u32_of(&mut b)
        && let Some(record) = take(&mut b, n as usize)
        && let Some(c) = Call::decode(record)
    {
        calls.push(c);
    }
    Some((base, calls))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_survive_a_round_trip_and_a_torn_end() {
        let mut a = Call::simple("walk", 0x1234, &[1, 2, 3, 4, 5, 6]);
        a.regs.xmm[1] = 7;
        a.regs.mxcsr = 0x9fc0;
        a.memory.push((0x5000, vec![1, 2, 3]));
        let b = Call { name: "b".into(), frame: 9, order: 2, thread: 77, ..Default::default() };
        let file = encode(0x7ff6_0000_0000, &[a.clone(), b.clone()]);
        assert_eq!(decode(&file), Some((0x7ff6_0000_0000, vec![a.clone(), b])));
        assert_eq!(decode(&file[..file.len() - 1]), Some((0x7ff6_0000_0000, vec![a.clone()])));
        assert_eq!(a.stack.len(), 40 + 16);
        assert_eq!(decode(b"something else"), None);
    }
}
