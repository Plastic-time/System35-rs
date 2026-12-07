//! Suppress Windows prompt sounds in the isolated testing process only.
//!
//! MessageBox calls win32u through user32's NtUserMessageBeep import, outside
//! the game's audio sink. Replacing that one import leaves dialog flags and
//! pixels intact and never changes an audio session or system volume.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE,
    PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_PROTECTION_FLAGS, PAGE_READONLY, PAGE_READWRITE,
    PAGE_WRITECOPY, VirtualProtect, VirtualQuery,
};

/// The MessageBeep thunk must be readable code.
const CODE: &[PAGE_PROTECTION_FLAGS] = &[
    PAGE_EXECUTE_READ,
    PAGE_EXECUTE_READWRITE,
    PAGE_EXECUTE_WRITECOPY,
];
/// The import slot must be a readable data page: making it writable for the
/// replacement then never removes execute access from code.
const DATA: &[PAGE_PROTECTION_FLAGS] = &[PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY];

static CALLS: AtomicUsize = AtomicUsize::new(0);
pub(super) fn count() -> usize {
    CALLS.load(Ordering::Relaxed)
}
unsafe extern "system" fn silent(_: u32) -> i32 {
    CALLS.fetch_add(1, Ordering::Relaxed);
    1
}
fn unsupported() -> Error {
    Error::Win32 {
        operation: "isolate Windows prompt sound",
        code: 0,
    }
}
/// Accept only a committed region with one of `allowed` protections and no
/// guard page that covers the whole span, before any read through it.
fn mapped(address: usize, length: usize, allowed: &[PAGE_PROTECTION_FLAGS]) -> Result<(), Error> {
    let mut info = MEMORY_BASIC_INFORMATION::default();
    // SAFETY: VirtualQuery only queries this process's mapping; info is a
    // correctly sized writable stack value and no pointer is retained.
    let n = unsafe { VirtualQuery(address as *const _, &mut info, std::mem::size_of_val(&info)) };
    let end = address.checked_add(length).ok_or_else(unsupported)?;
    if n == 0
        || info.State != MEM_COMMIT
        || info.Protect & PAGE_GUARD != 0
        || !allowed.contains(&(info.Protect & 0xff))
        || end
            > (info.BaseAddress as usize)
                .checked_add(info.RegionSize)
                .ok_or_else(unsupported)?
    {
        return Err(unsupported());
    }
    Ok(())
}
pub(super) fn silence() -> Result<(), Error> {
    static RESULT: OnceLock<Result<(), Error>> = OnceLock::new();
    *RESULT.get_or_init(install)
}
fn install() -> Result<(), Error> {
    // SAFETY: these are already loaded system modules and terminated constant
    // export names. GetProcAddress returns process-local addresses only.
    let (beep, expected) = unsafe {
        let user = GetModuleHandleW(w!("user32.dll"));
        let native = GetModuleHandleW(w!("win32u.dll"));
        let beep = GetProcAddress(user, c"MessageBeep".as_ptr().cast()).ok_or_else(unsupported)?;
        let native =
            GetProcAddress(native, c"NtUserMessageBeep".as_ptr().cast()).ok_or_else(unsupported)?;
        (beep as usize, native as usize)
    };
    mapped(beep, 12, CODE)?;
    // SAFETY: the OS export and its 12-byte mapped span were checked above.
    let code = unsafe { std::slice::from_raw_parts(beep as *const u8, 12) };
    // The observed x64 and x86 exports are import thunks. Unknown forms fail
    // before any window opens instead of allowing an unsilenced test.
    let slot = if cfg!(target_pointer_width = "64") && code[..3] == [0x48, 0xff, 0x25] {
        let displacement = i32::from_le_bytes(code[3..7].try_into().map_err(|_| unsupported())?);
        beep.checked_add(7)
            .and_then(|p| p.checked_add_signed(displacement as isize))
            .ok_or_else(unsupported)?
    } else if cfg!(target_pointer_width = "32")
        && code[..8] == [0x8b, 0xff, 0x55, 0x8b, 0xec, 0x5d, 0xff, 0x25]
    {
        u32::from_le_bytes(code[8..12].try_into().map_err(|_| unsupported())?) as usize
    } else {
        return Err(unsupported());
    };
    if !slot.is_multiple_of(std::mem::align_of::<usize>()) {
        return Err(unsupported());
    }
    mapped(slot, std::mem::size_of::<usize>(), DATA)?;
    // SAFETY: this is the aligned, mapped pointer slot selected by the checked
    // OS thunk. Its target must be exactly the expected win32u export.
    if unsafe { (slot as *const usize).read_volatile() } != expected {
        return Err(unsupported());
    }
    let mut previous = 0;
    // SAFETY: only this process's pointer-sized import slot is made writable.
    // Its original protection is restored immediately after the replacement.
    unsafe {
        check(
            VirtualProtect(
                slot as *const _,
                std::mem::size_of::<usize>(),
                PAGE_READWRITE,
                &mut previous,
            ),
            "VirtualProtect prompt import",
        )?;
        (slot as *mut usize).write_volatile(silent as *const () as usize);
        let mut unused = 0;
        check(
            VirtualProtect(
                slot as *const _,
                std::mem::size_of::<usize>(),
                previous,
                &mut unused,
            ),
            "restore prompt import protection",
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::{
        MEM_RELEASE, MEM_RESERVE, PAGE_NOACCESS, VirtualAlloc, VirtualFree,
    };

    /// Allocate, query and free pages only; nothing is dereferenced.
    fn region(kind: u32, protection: PAGE_PROTECTION_FLAGS) -> usize {
        // SAFETY: a fresh private allocation in this process.
        let address = unsafe { VirtualAlloc(null(), 4096, kind, protection) };
        assert!(!address.is_null());
        address as usize
    }
    fn release(address: usize) {
        // SAFETY: the address came from VirtualAlloc above.
        assert_ne!(unsafe { VirtualFree(address as *mut _, 0, MEM_RELEASE) }, 0);
    }

    #[test]
    fn unreadable_guard_and_wrong_kind_pages_are_refused_before_a_read() {
        let commit = MEM_RESERVE | MEM_COMMIT;
        for (kind, protection) in [
            (MEM_RESERVE, PAGE_READWRITE),
            (commit, PAGE_NOACCESS),
            (commit, PAGE_READWRITE | PAGE_GUARD),
            (commit, PAGE_EXECUTE_READ),
        ] {
            let address = region(kind, protection);
            assert!(
                mapped(address, 8, DATA).is_err(),
                "{kind:#x} {protection:#x}"
            );
            release(address);
        }
        let address = region(commit, PAGE_READWRITE);
        assert!(mapped(address, 8, DATA).is_ok());
        assert!(mapped(address, 8, CODE).is_err());
        assert!(mapped(address + 4090, 8, DATA).is_err());
        release(address);
    }
}
