//! Native USB & removable drive enumeration, safe eject (`IOCTL_STORAGE_EJECT_MEDIA`), and
//! `rstrtmgr.dll` locking-process inspector.
use std::collections::HashSet;
use std::ffi::c_void;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Ioctl::{
    FSCTL_DISMOUNT_VOLUME, FSCTL_LOCK_VOLUME, IOCTL_STORAGE_EJECT_MEDIA,
    IOCTL_STORAGE_MEDIA_REMOVAL,
};
use windows::Win32::System::IO::DeviceIoControl;

const DRIVE_REMOVABLE: u32 = 2;
const GENERIC_READ_WRITE: u32 = 0x8000_0000 | 0x4000_0000;
const ERROR_MORE_DATA_U32: u32 = 234;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovableDrive {
    pub letter: char,
    pub label: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockingApp {
    pub pid: u32,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EjectResult {
    Ejected,
    LockedBy(Vec<LockingApp>),
    Failed(String),
}

/// Fast zero-polling enumeration of active removable/USB drives (`DRIVE_REMOVABLE`).
pub fn list_removable_drives() -> Vec<RemovableDrive> {
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u8 {
        if (mask & (1 << i)) == 0 {
            continue;
        }
        let letter = (b'A' + i) as char;
        // Skip legacy floppy A:/B: to avoid mechanical/driver stalls.
        if letter == 'A' || letter == 'B' {
            continue;
        }
        let root = format!("{letter}:\\");
        let root_w = HSTRING::from(root.as_str());
        if unsafe { GetDriveTypeW(PCWSTR(root_w.as_ptr())) } != DRIVE_REMOVABLE {
            continue;
        }
        let mut vol_name = [0u16; 128];
        let _ = unsafe {
            GetVolumeInformationW(
                PCWSTR(root_w.as_ptr()),
                Some(&mut vol_name),
                None,
                None,
                None,
                None,
            )
        };
        let label = crate::util::text(&vol_name);
        let label = if label.is_empty() { format!("USB Drive ({letter}:)") } else { label };
        let (mut free_bytes, mut total_bytes) = (0u64, 0u64);
        let _ = unsafe { GetDiskFreeSpaceExW(PCWSTR(root_w.as_ptr()), Some(&mut free_bytes), Some(&mut total_bytes), None) };
        out.push(RemovableDrive { letter, label, total_bytes, free_bytes });
    }
    out
}

// ---------------------------------------------------------------------------
// Restart Manager (`rstrtmgr.dll`) Locking-Process Inspector (shared FFI from uninstall.rs)
// ---------------------------------------------------------------------------

use crate::uninstall::{RmEndSession, RmGetList, RmProcessInfo, RmRegisterResources, RmStartSession};

/// Query Windows Restart Manager (`rstrtmgr.dll`) for apps currently holding open files on `paths`.
pub fn find_locking_apps(paths: &[String]) -> Vec<LockingApp> {
    if paths.is_empty() {
        return Vec::new();
    }
    let mut session = 0u32;
    let mut key = [0u16; 64];
    if unsafe { RmStartSession(&mut session, 0, key.as_mut_ptr()) } != 0 {
        return Vec::new();
    }
    let wide_storage: Vec<Vec<u16>> = paths.iter().map(|p| p.encode_utf16().chain([0]).collect()).collect();
    let ptrs: Vec<*const u16> = wide_storage.iter().map(|v| v.as_ptr()).collect();
    let mut out = Vec::new();
    unsafe {
        if RmRegisterResources(session, ptrs.len() as u32, ptrs.as_ptr(), 0, std::ptr::null(), 0, std::ptr::null()) == 0 {
            let mut needed = 0u32;
            let mut count = 0u32;
            let mut reasons = 0u32;
            let r = RmGetList(session, &mut needed, &mut count, std::ptr::null_mut(), &mut reasons);
            if r == ERROR_MORE_DATA_U32 && needed > 0 {
                let cap = needed.min(64);
                let mut infos = vec![RmProcessInfo::default(); cap as usize];
                count = cap;
                if RmGetList(session, &mut needed, &mut count, infos.as_mut_ptr(), &mut reasons) == 0 {
                    let mut seen = HashSet::new();
                    for info in infos.into_iter().take(count as usize) {
                        let pid = info.process.dw_process_id;
                        if pid == 0 || !seen.insert(pid) {
                            continue;
                        }
                        let mut name = crate::util::text(&info.str_app_name);
                        if name.is_empty() {
                            if let Some(p) = crate::util::process_path(pid) {
                                name = crate::util::file_stem(&p);
                            }
                        }
                        if name.is_empty() {
                            name = format!("Process {pid}");
                        }
                        out.push(LockingApp { pid, name });
                    }
                }
            }
        }
        let _ = RmEndSession(session);
    }
    out
}

fn collect_probe_files(letter: char) -> Vec<String> {
    let root = format!("{letter}:\\");
    let mut files = vec![root.clone()];
    for entry in std::fs::read_dir(&root).into_iter().flatten().flatten().take(32) {
        if entry.file_type().is_ok_and(|ft| ft.is_file()) {
            files.push(entry.path().to_string_lossy().into_owned());
        }
    }
    files
}

/// Safely lock, dismount, and eject removable drive `letter` (`FSCTL_LOCK_VOLUME` ->
/// `FSCTL_DISMOUNT_VOLUME` -> `IOCTL_STORAGE_MEDIA_REMOVAL(false)` -> `IOCTL_STORAGE_EJECT_MEDIA`).
/// If the volume cannot be locked because files are in use, queries `rstrtmgr.dll` to report the
/// blocking applications cleanly!
pub fn eject_drive(letter: char) -> EjectResult {
    let up = letter.to_ascii_uppercase();
    if !up.is_ascii_uppercase() {
        return EjectResult::Failed("Invalid drive letter".into());
    }
    let vol = format!(r"\\.\{up}:");
    let vol_w = HSTRING::from(vol.as_str());
    let handle = unsafe {
        CreateFileW(
            PCWSTR(vol_w.as_ptr()),
            GENERIC_READ_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            Default::default(),
            None,
        )
    };
    let Ok(handle) = handle else {
        let blockers = find_locking_apps(&collect_probe_files(up));
        if !blockers.is_empty() {
            return EjectResult::LockedBy(blockers);
        }
        return EjectResult::Failed(format!("Could not open drive {up}:"));
    };
    if handle == INVALID_HANDLE_VALUE {
        return EjectResult::Failed(format!("Drive {up}: not available"));
    }

    let mut bytes_ret = 0u32;
    let locked = unsafe {
        DeviceIoControl(handle, FSCTL_LOCK_VOLUME, None, 0, None, 0, Some(&mut bytes_ret), None).is_ok()
    };
    if !locked {
        unsafe { let _ = CloseHandle(handle); }
        let blockers = find_locking_apps(&collect_probe_files(up));
        if !blockers.is_empty() {
            return EjectResult::LockedBy(blockers);
        }
        return EjectResult::Failed(format!("Drive {up}: is currently in use"));
    }

    let dismounted = unsafe {
        DeviceIoControl(handle, FSCTL_DISMOUNT_VOLUME, None, 0, None, 0, Some(&mut bytes_ret), None).is_ok()
    };
    let prevent = [0u8; 1]; // PREVENT_MEDIA_REMOVAL { PreventMediaRemoval: FALSE }
    unsafe {
        let _ = DeviceIoControl(
            handle,
            IOCTL_STORAGE_MEDIA_REMOVAL,
            Some(prevent.as_ptr() as *const c_void),
            1,
            None,
            0,
            Some(&mut bytes_ret),
            None,
        );
    }
    let ejected = unsafe {
        DeviceIoControl(handle, IOCTL_STORAGE_EJECT_MEDIA, None, 0, None, 0, Some(&mut bytes_ret), None).is_ok()
    };
    unsafe { let _ = CloseHandle(handle); }

    if dismounted || ejected {
        EjectResult::Ejected
    } else {
        EjectResult::Failed(format!("Could not eject drive {up}:"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_removable_drives_and_rejects_invalid_letter() {
        let drives = list_removable_drives();
        for d in &drives {
            assert!(d.letter.is_ascii_uppercase());
            assert!(!d.label.is_empty());
        }
        assert!(matches!(eject_drive('1'), EjectResult::Failed(_)));
    }
}
