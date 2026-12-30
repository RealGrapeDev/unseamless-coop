//! Reading a snapshot folder.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READONLY, UnmapViewOfFile,
};

use crate::meta::Meta;
use crate::win::{Doing, Handle, Res};

/// An opened snapshot. The memory file is mapped, not loaded.
pub struct Snap {
    pub dir: PathBuf,
    pub meta: Meta,
    view: *const u8,
    len: usize,
}
// SAFETY: a read-only view.
unsafe impl Send for Snap {}
// SAFETY: as above.
unsafe impl Sync for Snap {}

impl Snap {
    pub fn open(dir: &Path) -> Res<Snap> {
        use std::os::windows::io::AsRawHandle;
        let text = std::fs::read_to_string(dir.join("snapshot.txt")).doing("snapshot.txt (is this a finished snapshot folder?)")?;
        let meta = Meta::parse(&text)?;
        let file = std::fs::File::open(dir.join("memory.bin")).doing("memory.bin")?;
        let len = file.metadata().doing("memory.bin")?.len();
        if len != meta.file_size {
            return Err("memory.bin has the wrong size".into());
        }
        // SAFETY: a read-only mapping of the whole file; it lives until drop.
        let view = unsafe {
            let map =
                Handle(CreateFileMappingW(HANDLE(file.as_raw_handle()), None, PAGE_READONLY, 0, 0, None).doing("mapping memory.bin")?);
            MapViewOfFile(map.0, FILE_MAP_READ, 0, 0, 0).Value
        };
        if view.is_null() {
            return Err("memory.bin could not be mapped".into());
        }
        Ok(Snap { dir: dir.into(), meta, view: view.cast(), len: len as usize })
    }

    /// The bytes at an address, as far as they lie in one region.
    pub fn bytes(&self, at: u64, len: usize) -> Option<&[u8]> {
        let r = self.meta.region(at).filter(|r| r.state.has_bytes())?;
        let from = (r.file + (at - r.at)) as usize;
        (at + len as u64 <= r.end() && from + len <= self.len).then_some(())?;
        // SAFETY: inside the view, which is never written.
        Some(unsafe { std::slice::from_raw_parts(self.view.add(from), len) })
    }

    /// Copies bytes, across regions if need be. False when any of them is missing.
    pub fn read(&self, at: u64, out: &mut [u8]) -> bool {
        let mut done = 0;
        while done < out.len() {
            let a = at.wrapping_add(done as u64);
            let Some(r) = self.meta.region(a) else { return false };
            let n = (out.len() - done).min((r.end() - a) as usize);
            let Some(b) = self.bytes(a, n) else { return false };
            out[done..done + n].copy_from_slice(b);
            done += n;
        }
        true
    }

    pub fn u64(&self, at: u64) -> Option<u64> {
        let mut b = [0; 8];
        self.read(at, &mut b).then(|| u64::from_le_bytes(b))
    }
    pub fn u32(&self, at: u64) -> Option<u32> {
        let mut b = [0; 4];
        self.read(at, &mut b).then(|| u32::from_le_bytes(b))
    }
    pub fn u8(&self, at: u64) -> Option<u8> {
        let mut b = [0];
        self.read(at, &mut b).then_some(b[0])
    }

    /// Whether an address lies in the exe's image.
    pub fn in_exe(&self, at: u64) -> bool {
        at >= self.meta.exe_base && at < self.meta.exe_base + self.meta.exe_size
    }

    /// The class name behind a vtable of the exe (compiler-made type information, nothing from the heap).
    pub fn class(&self, vtable: u64) -> Option<String> {
        let locator = self.u64(vtable.checked_sub(8)?).filter(|l| self.in_exe(*l))?;
        (self.u32(locator)? == 1).then_some(())?;
        let base = locator - u64::from(self.u32(locator + 20)?);
        let name = base + u64::from(self.u32(locator + 12)?) + 16;
        self.in_exe(name).then_some(())?;
        let s: String = (0..160).map_while(|i| self.u8(name + i).filter(u8::is_ascii_graphic)).map(char::from).collect();
        s.starts_with(".?A").then(|| s[4..].trim_end_matches("@@").to_string())
    }

    /// Every object that starts with this vtable: aligned words of private, writable memory that hold its address.
    pub fn objects(&self, vtable: u64, max: usize) -> Vec<u64> {
        let mut out = vec![];
        for r in self.meta.regions.iter().filter(|r| r.kind == 0x20000 && r.state.has_bytes() && r.protect & 0xCC != 0) {
            // Stacks hold stale copies.
            let Some(b) = self.bytes(r.at, r.size as usize) else { continue };
            for (i, w) in b.as_chunks::<8>().0.iter().enumerate() {
                if u64::from_le_bytes(*w) == vtable {
                    out.push(r.at + i as u64 * 8);
                    if out.len() == max {
                        return out;
                    }
                }
            }
        }
        out
    }
}

impl Drop for Snap {
    fn drop(&mut self) {
        // SAFETY: our own view, released once.
        unsafe {
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view.cast_mut().cast() });
        }
    }
}
