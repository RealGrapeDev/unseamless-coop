//! The few parts of a loaded image the tools need: exports, the thread-local slot, the unwind table (pure).

/// Reads memory of whatever holds the image.
pub type Read<'a> = &'a dyn Fn(u64, &mut [u8]) -> bool;

fn u32_at(read: Read, at: u64) -> Option<u32> {
    let mut b = [0; 4];
    read(at, &mut b).then(|| u32::from_le_bytes(b))
}

fn directory(read: Read, base: u64, index: u64) -> Option<(u64, u32)> {
    let mut mz = [0; 2];
    (read(base, &mut mz) && &mz == b"MZ").then_some(())?;
    let nt = base + u64::from(u32_at(read, base + 0x3c)?);
    (u32_at(read, nt)? == 0x4550).then_some(())?;
    let entry = nt + 24 + 112 + index * 8;
    let (rva, size) = (u32_at(read, entry)?, u32_at(read, entry + 4)?);
    (rva != 0).then_some((base + u64::from(rva), size))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Export {
    pub name: String,
    pub at: u64,
    /// The entry only names a function of another module.
    pub forwarded: bool,
}

pub fn exports(read: Read, base: u64) -> Vec<Export> {
    let go = || -> Option<Vec<Export>> {
        let (dir, size) = directory(read, base, 0)?;
        let mut table = vec![0u8; size as usize];
        read(dir, &mut table).then_some(())?;
        let word = |at: usize| table.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
        let inside = |rva: u32| (base + u64::from(rva)).checked_sub(dir).map(|o| o as usize);
        let count = word(24)?;
        let (functions, names, ordinals) = (inside(word(28)?)?, inside(word(32)?)?, inside(word(36)?)?);
        let mut out = vec![];
        for i in 0..count as usize {
            let name = inside(word(names + i * 4)?)?;
            let name: String = table.get(name..)?.iter().take_while(|c| **c != 0).map(|c| *c as char).collect();
            let o = table.get(ordinals + i * 2..ordinals + i * 2 + 2)?;
            let rva = word(functions + usize::from(u16::from_le_bytes([o[0], o[1]])) * 4)?;
            let at = base + u64::from(rva);
            out.push(Export { name, at, forwarded: at >= dir && at < dir + u64::from(size) });
        }
        Some(out)
    };
    go().unwrap_or_default()
}

/// The image's unwind table: address and size in bytes.
pub fn unwind_table(read: Read, base: u64) -> Option<(u64, u32)> {
    directory(read, base, 3)
}

/// The image's thread-local slot number, if it uses thread-local data.
pub fn tls_index(read: Read, base: u64) -> Option<u32> {
    let (dir, _) = directory(read, base, 9)?;
    let mut b = [0; 8];
    // AddressOfIndex, already relocated.
    read(dir + 16, &mut b).then_some(())?;
    u32_at(read, u64::from_le_bytes(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win;

    #[test]
    fn exports_of_a_system_module_agree_with_windows() {
        let me = windows::Win32::Foundation::HANDLE(-1isize as *mut _);
        let read = |at: u64, out: &mut [u8]| win::read(me, at, out);
        let k = win::modules(me).into_iter().find(|m| m.name.eq_ignore_ascii_case("kernel32.dll")).unwrap();
        let e = exports(&read, k.base);
        let find = |n: &str| e.iter().find(|e| e.name == n).unwrap();
        let module = windows::Win32::Foundation::HMODULE(k.base as *mut _);
        let real = unsafe { windows::Win32::System::LibraryLoader::GetProcAddress(module, windows::core::s!("CreateFileW")) };
        assert_eq!(find("CreateFileW").at, real.unwrap() as usize as u64);
        assert!(find("EnterCriticalSection").forwarded && !find("CreateFileW").forwarded);
        assert!(unwind_table(&read, k.base).unwrap().1 > 1000);
    }
}
