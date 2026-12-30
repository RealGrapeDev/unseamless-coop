//! Is the watched game code still the code of the executable on disk? (Reads only; the decoding is `sites.rs`.)

use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW,
};
use windows::core::PCWSTR;

use crate::game::mem::{self, Fields};
use crate::game::patch;
use crate::sites::{self, Leads, Site, WATCHED};

/// What became of one watched range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Vanilla,
    /// Changed, and what the log says about it.
    Changed(String),
    /// It could not be compared (never taken for vanilla).
    Unknown,
}

/// The on-disk bytes of every watched range, read once.
pub struct Disk(Vec<Option<Vec<u8>>>);

impl Disk {
    pub fn load(exe: Option<&Path>, base: usize) -> Self {
        let file = exe.and_then(|p| File::open(p).ok());
        let Some(mut file) = file else { return Self(vec![None; WATCHED.len()]) };
        Self(WATCHED.iter().map(|s| on_disk(&mut file, base, s)).collect())
    }

    /// Compare one of [`WATCHED`] with what is in memory now.
    pub fn check(&self, site: &Site) -> State {
        let disk = WATCHED.iter().position(|s| s == site).and_then(|i| self.0[i].as_ref());
        let Some(disk) = disk else { return State::Unknown };
        let at = mem::at(0x1_4000_0000) + site.rva as usize;
        let mut live = vec![0u8; disk.len()];
        // Our own replaced calls are no change by another tool.
        if !patch::read_without_ours(at, &mut live) {
            return State::Unknown;
        }
        let runs = sites::runs(disk, &live);
        if runs.is_empty() {
            return State::Vanilla;
        }
        let told: Vec<String> = runs
            .iter()
            .take(6)
            .map(|(offset, len)| {
                // A changed jump target starts one byte before its first changed byte.
                let from = (*offset as usize).saturating_sub(1);
                let place = [*offset as usize, from]
                    .into_iter()
                    .map(|o| follow((at + o) as u64))
                    .find(|w| w.is_some())
                    .flatten()
                    .unwrap_or_else(|| "no jump there".into());
                format!("+{offset:#x} ({len} bytes, {place})")
            })
            .collect();
        State::Changed(format!("{} place(s): {}", runs.len(), told.join(", ")))
    }
}

/// The bytes of one range in the executable file.
fn on_disk(file: &mut File, base: usize, site: &Site) -> Option<Vec<u8>> {
    let pe = base + mem::u32_at(base + 0x3C)? as usize;
    let sections = u16::from_le_bytes(mem::read(pe + 6)?) as usize;
    let table = pe + 24 + u16::from_le_bytes(mem::read(pe + 20)?) as usize;
    for i in 0..sections.min(32) {
        let header = mem::read::<40>(table + i * 40)?;
        let h = Fields(&header);
        let (rva, raw_size, raw_at) = (h.u32(12), h.u32(16), h.u32(20));
        if site.rva >= rva && site.rva + site.len <= rva.checked_add(raw_size)? {
            let mut out = vec![0u8; site.len as usize];
            file.seek(SeekFrom::Start((raw_at + (site.rva - rva)) as u64)).ok()?;
            file.read_exact(&mut out).ok()?;
            return Some(out);
        }
    }
    None
}

/// Follow a jump or call at `at` to the module it ends in (through at most four hops: hooks go by way of a small
/// block of their own).
pub fn follow(mut at: u64) -> Option<String> {
    let mut hops = 0;
    loop {
        let code = mem::read::<16>(at as usize)?;
        let next = match sites::leads(at, &code) {
            Leads::To(t) => t,
            Leads::Through(p) => mem::ptr(p as usize)? as u64,
            // The chain ends in code that is no plain jump: that code's owner is the answer, if there was a jump.
            Leads::Nowhere => return (hops > 0).then(|| owner(at)),
        };
        // A target that is not mapped was no jump after all.
        mem::u8_at(next as usize)?;
        hops += 1;
        at = next;
        if hops == 4 {
            return Some(owner(at));
        }
    }
}

/// "to <file name>" for the module an address belongs to.
fn owner(at: u64) -> String {
    let mut module = HMODULE::default();
    // SAFETY: asks which module holds an address; the reference count is left alone.
    let found = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(at as *const u16),
            &mut module,
        )
    };
    match found.ok().and_then(|()| module_path(Some(module))) {
        // The file name only: the folder can hold the Windows user name.
        Some(p) => format!("leads to {}", p.file_name().unwrap_or_default().to_string_lossy()),
        None => "leads to memory outside every module".into(),
    }
}

pub fn module_path(module: Option<HMODULE>) -> Option<PathBuf> {
    let mut buf = vec![0u16; 1024];
    // SAFETY: `buf` is a valid writable buffer; the length comes back.
    let n = unsafe { GetModuleFileNameW(module, &mut buf) } as usize;
    (n > 0 && n < buf.len()).then(|| PathBuf::from(OsString::from_wide(&buf[..n])))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every address of this crate against the real executable, mapped as a file (nothing of it runs):
    /// `USC_GAME_EXE=<eldenring.exe> cargo test -p render-tune -- --ignored real_executable`.
    #[test]
    #[ignore = "needs the path of the game's executable"]
    fn real_executable() {
        use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_AS_IMAGE_RESOURCE, LoadLibraryExW};
        let exe = PathBuf::from(std::env::var_os("USC_GAME_EXE").expect("USC_GAME_EXE"));
        // SAFETY: maps the file as an image without running or binding any of it; the low bits of the handle are flags.
        let module = unsafe { LoadLibraryExW(&windows::core::HSTRING::from(exe.as_os_str()), None, LOAD_LIBRARY_AS_IMAGE_RESOURCE) }.unwrap();
        let base = module.0 as usize & !0xFFFF;
        mem::use_image(base);
        assert!(mem::is_supported(base), "the header check accepts this file");
        let disk = Disk::load(Some(&exe), base);
        for site in &WATCHED {
            assert_eq!(disk.check(site), State::Vanilla, "{}", site.name);
        }
        // Every call that is replaced holds what we say, in one cache line, and its target starts a function there.
        for call in crate::timers::CALLS.iter().map(|(_, c)| c).chain([&sites::UPDATE, &sites::LOOP]) {
            assert_eq!(mem::read::<5>(mem::at(call.at as usize)), Some(call.bytes()), "{}", call.name);
            assert!(sites::in_one_line(call.at), "{}", call.name);
        }
        crate::game::overlap::tests::against_the_game();
        #[cfg(feature = "profile-session")]
        crate::game::auto::tests::against_the_game();
        // The chunk times are on, and the table adds up once its first numbers are filled in as the game does.
        assert_eq!(mem::u8_at(mem::at(0x1_43C2_B861)), Some(1));
        let mut table = mem::read::<{ crate::timers::CHUNK_ROWS * crate::timers::CHUNK_ROW }>(mem::at(0x1_43C2_BE50)).unwrap();
        let mut next = 0;
        for row in table.as_chunks_mut::<{ crate::timers::CHUNK_ROW }>().0 {
            row[0x21] = next;
            next += if row[0xC] != 0 { row[0xC] } else { row[8] };
        }
        let halves = crate::timers::chunk_halves(&table).unwrap();
        assert_eq!(halves.iter().filter(|h| **h == crate::timers::Half::Now).count(), 15);
        // The pools' block sizes and the clean-up numbers as their constructors write them.
        for (at, value) in [(0x1_41B0_5C01 + 1, 0x0800_0000), (0x1_41B0_5BDC + 2, 0x1000_0000), (0x1_41B0_5BE9 + 1, 0x80_0000)] {
            assert_eq!(mem::u32_at(mem::at(at)), Some(value));
        }
        for (i, value) in crate::values::PIPELINES.into_iter().enumerate() {
            let at = mem::at(0x1_41B0_162F + i * 10);
            assert_eq!((mem::u32_at(at + 2), mem::u32_at(at + 6)), (Some(0x4EC + i as u32 * 4), Some(value)), "{i}");
        }
        // The getter behind the scene list's fourth slot: `return [this + 0x38]`.
        assert_eq!(mem::read::<5>(mem::at(0x1_41B6_7B80)), Some([0x48, 0x8B, 0x41, 0x38, 0xC3]));
        // The two readers of the light-box byte test exactly +0x658.
        for (at, code) in [(0x1_41A8_E4C5, [0x41, 0x80, 0xBE]), (0x1_41A8_FA1B, [0x44, 0x38, 0xBF])] {
            assert_eq!(mem::read::<3>(mem::at(at)), Some(code));
            assert_eq!(mem::u32_at(mem::at(at) + 3), Some(0x658));
        }
        // The refresh rule compares the age with +0xBD0 and the angle with +0x16E4 + 4 * i.
        assert_eq!(mem::u32_at(mem::at(0x1_41AE_8B89) + 3), Some(0xBD0));
        assert_eq!(mem::u32_at(mem::at(0x1_41AE_8B02) + 6), Some(0x16E4));
    }

    #[test]
    fn a_jump_is_followed_to_its_module() {
        // A jump block in our own memory that leads into kernel32 or ntdll, written as an absolute indirect jump.
        // SAFETY: only its address is taken.
        let target = unsafe {
            windows::Win32::System::LibraryLoader::GetProcAddress(
                windows::Win32::System::LibraryLoader::GetModuleHandleW(windows::core::w!("ntdll.dll")).unwrap(),
                windows::core::s!("NtClose"),
            )
        }
        .unwrap() as usize as u64;
        let mut block = vec![0xFFu8, 0x25, 0, 0, 0, 0];
        block.extend(target.to_le_bytes());
        block.extend([0u8; 16]);
        let told = follow(block.as_ptr() as u64).unwrap();
        assert_eq!(told.to_lowercase(), "leads to ntdll.dll");
        assert_eq!(follow([0x90u8; 16].as_ptr() as u64), None);
        assert_eq!(owner(block.as_ptr() as u64), "leads to memory outside every module");
    }
}
