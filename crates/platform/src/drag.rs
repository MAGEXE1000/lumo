//! Native Windows OLE drag-out (`DoDragDrop`) and non-blocking File Shelf metadata.
//!
//! Uses `SHCreateShellItemArrayFromIDLists` -> `IShellItemArray::BindToHandler(BHID_DataObject)`
//! for Explorer-identical file drags (with automatic `IDataObject` `CF_HDROP` + `CF_UNICODETEXT`
//! fallback), and `IDataObject` (`CF_UNICODETEXT` + `UniformResourceLocatorW` when URL) for text.
use std::path::{Path, PathBuf};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::System::Com::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_MBUTTON, MK_RBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};

/// Win32 `DRIVE_REMOTE` constant returned by `GetDriveTypeW`.
const DRIVE_REMOTE: u32 = 4;

/// Outcome of a Windows OLE `DoDragDrop` operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragOutcome {
    Copied,
    Moved,
    Linked,
    Cancelled,
    Failed,
}

/// Lightweight metadata for a file or folder held on Lumo's File Shelf.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShelfFileMeta {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    pub is_remote: bool,
    pub ext: String,
}

/// Detect UNC network paths (`\\server\share`, `//server/share`, `\\?\UNC\server\share`).
fn is_unc_path(raw: &str) -> bool {
    let s = raw.trim();
    if s.starts_with(r"\\?\UNC\") || s.starts_with(r"\\?\unc\") {
        return true;
    }
    if s.starts_with(r"\\?\") || s.starts_with(r"\\.\") {
        return false;
    }
    s.starts_with(r"\\") || s.starts_with("//")
}

/// Extract normalized Windows drive root (`"C:\\"`) when `raw` begins with a drive letter
/// (including extended-length `\\?\C:\...` paths).
fn drive_root(raw: &str) -> Option<String> {
    let s = raw.trim();
    let stripped = s.strip_prefix(r"\\?\").unwrap_or(s);
    let bytes = stripped.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(format!("{}:\\", (bytes[0] as char).to_ascii_uppercase()))
    } else {
        None
    }
}

/// Check whether `path` resides on a UNC share or mapped network drive (`DRIVE_REMOTE`)
/// without issuing any blocking filesystem `stat()` I/O.
pub fn is_remote_path(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    if is_unc_path(&raw) {
        return true;
    }
    if let Some(root) = drive_root(&raw) {
        let wide = HSTRING::from(root);
        let kind = unsafe { GetDriveTypeW(&wide) };
        if kind == DRIVE_REMOTE {
            return true;
        }
    }
    false
}

/// Fast, non-blocking metadata probe for a shelved file or folder.
/// Detects UNC paths and mapped `DRIVE_REMOTE` drives BEFORE calling `std::fs::metadata`
/// so offline network shares can never stall the UI thread.
pub fn file_meta(path: &Path) -> ShelfFileMeta {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let ext = path
        .extension()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let is_remote = is_remote_path(path);
    let (size, is_dir) = if is_remote {
        (0, ext.is_empty() && path.to_string_lossy().ends_with(['\\', '/']))
    } else {
        match std::fs::metadata(path) {
            Ok(m) => {
                let dir = m.is_dir();
                (if dir { 0 } else { m.len() }, dir)
            }
            Err(_) => (0, false),
        }
    };
    ShelfFileMeta {
        path: path.to_path_buf(),
        name,
        size,
        is_dir,
        is_remote,
        ext: if is_dir { String::new() } else { ext },
    }
}

/// True when `text` is a single trimmed `http://` or `https://` URL.
fn is_http_url(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty()
        && !t.contains(char::is_whitespace)
        && (t.starts_with("https://") || t.starts_with("http://"))
        && t.len() > 8
}

/// Normalize a path string to Windows backslashes for Win32 Shell PIDL & `CF_HDROP` APIs.
fn windows_path(p: &Path) -> String {
    p.to_string_lossy().replace('/', "\\")
}

/// Build the raw Win32 `DROPFILES` (`CF_HDROP`) memory payload:
/// 20-byte header (`pFiles = 20`, `fWide = 1`), followed by UTF-16LE NUL-terminated paths and a
/// trailing extra UTF-16 NUL terminator.
fn encode_dropfiles(paths: &[String]) -> Vec<u8> {
    let mut buf = vec![0u8; 20];
    // DROPFILES.pFiles = 20 (little-endian u32)
    buf[0..4].copy_from_slice(&20u32.to_le_bytes());
    // DROPFILES.fWide = TRUE (1) at offset 16 (little-endian u32)
    buf[16..20].copy_from_slice(&1u32.to_le_bytes());
    for p in paths {
        for u in p.encode_utf16().chain(std::iter::once(0u16)) {
            buf.extend_from_slice(&u.to_le_bytes());
        }
    }
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf
}

fn encode_utf16_nul(s: &str) -> Vec<u8> {
    let mut buf = Vec::with_capacity((s.len() + 1) * 2);
    for u in s.encode_utf16().chain(std::iter::once(0u16)) {
        buf.extend_from_slice(&u.to_le_bytes());
    }
    buf
}

fn map_drag_result(hr: HRESULT, effect: DROPEFFECT) -> DragOutcome {
    if hr == DRAGDROP_S_CANCEL {
        return DragOutcome::Cancelled;
    }
    if hr != DRAGDROP_S_DROP {
        return DragOutcome::Failed;
    }
    if effect == DROPEFFECT_NONE {
        DragOutcome::Cancelled
    } else if effect.0 & DROPEFFECT_MOVE.0 != 0 {
        DragOutcome::Moved
    } else if effect.0 & DROPEFFECT_LINK.0 != 0 && effect.0 & DROPEFFECT_COPY.0 == 0 {
        DragOutcome::Linked
    } else {
        DragOutcome::Copied
    }
}

/// RAII guard ensuring `OleInitialize` is active on the current STA thread and balanced cleanly.
struct OleGuard(bool);

impl OleGuard {
    fn acquire() -> std::result::Result<Self, HRESULT> {
        let hr = unsafe { OleInitialize(None) };
        match hr {
            Ok(()) => Ok(Self(true)),
            Err(e) if e.code() == S_FALSE => Ok(Self(true)),
            Err(e) if e.code() == RPC_E_CHANGED_MODE => Err(e.code()),
            Err(e) => Err(e.code()),
        }
    }
}

impl Drop for OleGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { OleUninitialize() };
        }
    }
}

#[implement(IDropSource)]
struct DropSource;

impl IDropSource_Impl for DropSource_Impl {
    fn QueryContinueDrag(&self, esc: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if esc.as_bool() || keys.contains(MK_RBUTTON) || keys.contains(MK_MBUTTON) {
            DRAGDROP_S_CANCEL
        } else if !keys.contains(MK_LBUTTON) {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

unsafe fn set_hglobal_data(data: &IDataObject, cf: u16, bytes: &[u8]) -> Result<()> {
    unsafe {
        let g = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let ptr = GlobalLock(g) as *mut u8;
        if ptr.is_null() {
            let _ = GlobalFree(Some(g));
            return Err(E_OUTOFMEMORY.into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        let _ = GlobalUnlock(g);
        let fmt = FORMATETC {
            cfFormat: cf,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let med = STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: g },
            ..Default::default()
        };
        if let Err(e) = data.SetData(&fmt, &med, true) {
            let _ = GlobalFree(Some(g));
            return Err(e);
        }
        Ok(())
    }
}

unsafe fn build_file_data_object(paths: &[String]) -> Result<IDataObject> {
    unsafe {
        // Primary path: Explorer-identical Shell `IDataObject` via `SHCreateShellItemArrayFromIDLists`.
        let mut ids: Vec<*const ITEMIDLIST> = Vec::with_capacity(paths.len());
        for p in paths {
            let pidl = ILCreateFromPathW(&HSTRING::from(p.as_str())) as *const ITEMIDLIST;
            if !pidl.is_null() {
                ids.push(pidl);
            }
        }
        if !ids.is_empty() {
            let array = SHCreateShellItemArrayFromIDLists(&ids);
            for pidl in ids {
                ILFree(Some(pidl));
            }
            if let Ok(arr) = array {
                if let Ok(obj) = arr.BindToHandler::<_, IDataObject>(None, &BHID_DataObject) {
                    return Ok(obj);
                }
            }
        }

        // Fallback path: Shell `SHCreateDataObject` carrying `CF_HDROP` + `CF_UNICODETEXT`.
        let data: IDataObject = SHCreateDataObject(None, None, None)?;
        let hdrop = encode_dropfiles(paths);
        set_hglobal_data(&data, CF_HDROP.0, &hdrop)?;
        let joined = paths.join("\r\n");
        let _ = set_hglobal_data(&data, CF_UNICODETEXT.0, &encode_utf16_nul(&joined));
        Ok(data)
    }
}

unsafe fn build_text_data_object(text: &str) -> Result<IDataObject> {
    unsafe {
        let data: IDataObject = SHCreateDataObject(None, None, None)?;
        set_hglobal_data(&data, CF_UNICODETEXT.0, &encode_utf16_nul(text))?;
        if is_http_url(text) {
            let url = text.trim();
            let cf_url_w = windows::Win32::System::DataExchange::RegisterClipboardFormatW(w!("UniformResourceLocatorW"));
            if cf_url_w != 0 {
                let _ = set_hglobal_data(&data, cf_url_w as u16, &encode_utf16_nul(url));
            }
            let cf_url_a = windows::Win32::System::DataExchange::RegisterClipboardFormatW(w!("UniformResourceLocator"));
            if cf_url_a != 0 {
                let mut ansi = url.as_bytes().to_vec();
                ansi.push(0);
                let _ = set_hglobal_data(&data, cf_url_a as u16, &ansi);
            }
        }
        Ok(data)
    }
}

fn primary_mouse_button_down() -> bool {
    unsafe {
        let button = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
        GetAsyncKeyState(button.0 as i32) < 0
    }
}

fn run_do_drag_drop(data: &IDataObject) -> DragOutcome {
    if !primary_mouse_button_down() {
        return DragOutcome::Cancelled;
    }
    let source: IDropSource = DropSource.into();
    let mut effect = DROPEFFECT_NONE;
    // Allow Copy or Link only — never Move-delete user originals when dragging from the Shelf.
    let hr = unsafe { DoDragDrop(data, &source, DROPEFFECT_COPY | DROPEFFECT_LINK, &mut effect) };
    map_drag_result(hr, effect)
}

/// Start a native Windows OLE drag-out for one or more file/folder paths (supports single items
/// and multi-file `"Drag all (N)"` batches).
///
/// Must be called on an STA thread (an idempotent `OleInitialize` guard is acquired automatically;
/// call from the UI thread or a dedicated STA worker thread with `AttachThreadInput`).
pub fn start_file_drag(paths: &[PathBuf]) -> DragOutcome {
    let cleaned: Vec<String> = paths
        .iter()
        .map(|p| windows_path(p))
        .filter(|s| !s.trim().is_empty())
        .collect();
    if cleaned.is_empty() {
        return DragOutcome::Cancelled;
    }
    let Ok(_ole) = OleGuard::acquire() else {
        return DragOutcome::Failed;
    };
    let Ok(data) = (unsafe { build_file_data_object(&cleaned) }) else {
        return DragOutcome::Failed;
    };
    run_do_drag_drop(&data)
}

/// Start a native Windows OLE drag-out for text (automatically attaches `UniformResourceLocatorW`
/// and `UniformResourceLocator` when `text` is an `http://` or `https://` URL).
///
/// Must be called on an STA thread (an idempotent `OleInitialize` guard is acquired automatically).
pub fn start_text_drag(text: &str) -> DragOutcome {
    if text.is_empty() {
        return DragOutcome::Cancelled;
    }
    let Ok(_ole) = OleGuard::acquire() else {
        return DragOutcome::Failed;
    };
    let Ok(data) = (unsafe { build_text_data_object(text) }) else {
        return DragOutcome::Failed;
    };
    run_do_drag_drop(&data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unc_and_drive_root_detection_avoids_blocking_network_paths() {
        assert!(is_unc_path(r"\\server\share\doc.pdf"));
        assert!(is_unc_path(r"//fileserver/public/a.txt"));
        assert!(is_unc_path(r"\\?\UNC\server\share\item.png"));
        assert!(!is_unc_path(r"C:\Users\Mauren\notes.txt"));
        assert!(!is_unc_path(r"\\?\C:\Users\Mauren\notes.txt"));

        assert_eq!(drive_root(r"c:\temp\a.txt").as_deref(), Some(r"C:\"));
        assert_eq!(drive_root(r"\\?\d:\work\b.rs").as_deref(), Some(r"D:\"));
        assert_eq!(drive_root(r"\\server\share\c.txt"), None);

        // Remote UNC meta returns immediately without touching the network!
        let remote = file_meta(Path::new(r"\\offline-server-do-not-dial\share\Report.PDF"));
        assert!(remote.is_remote);
        assert_eq!(remote.name, "Report.PDF");
        assert_eq!(remote.ext, "pdf");
        assert_eq!(remote.size, 0);
        assert!(!remote.is_dir);
    }

    #[test]
    fn local_file_and_dir_metadata_reads_cleanly() {
        let tmp_dir = std::env::temp_dir().join(format!("lumo-drag-meta-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp_dir);
        let tmp_file = tmp_dir.join("Sample.TXT");
        let _ = std::fs::write(&tmp_file, b"hello lumo shelf");

        let fm = file_meta(&tmp_file);
        assert!(!fm.is_remote);
        assert!(!fm.is_dir);
        assert_eq!(fm.name, "Sample.TXT");
        assert_eq!(fm.ext, "txt");
        assert_eq!(fm.size, 16);

        let dm = file_meta(&tmp_dir);
        assert!(!dm.is_remote);
        assert!(dm.is_dir);
        assert_eq!(dm.size, 0);
        assert_eq!(dm.ext, "");

        let _ = std::fs::remove_file(&tmp_file);
        let _ = std::fs::remove_dir(&tmp_dir);
    }

    #[test]
    fn dropfiles_hdrop_layout_is_valid_utf16_double_nul_terminated() {
        let paths = vec![r"C:\Temp\a.png".to_string(), r"D:\Docs\résumé.pdf".to_string()];
        let buf = encode_dropfiles(&paths);
        assert_eq!(&buf[0..4], &20u32.to_le_bytes());
        assert_eq!(&buf[16..20], &1u32.to_le_bytes());
        let units: Vec<u16> = buf[20..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        let mut expected: Vec<u16> = paths[0].encode_utf16().chain([0]).collect();
        expected.extend(paths[1].encode_utf16().chain([0]));
        expected.push(0);
        assert_eq!(units, expected);
    }

    #[test]
    fn url_detection_and_drag_outcome_mapping() {
        assert!(is_http_url("https://github.com/MAGEXE1000/lumo"));
        assert!(is_http_url("  http://example.com/a  "));
        assert!(!is_http_url("https://a.com two words"));
        assert!(!is_http_url("not a url"));
        assert!(!is_http_url("ftp://example.com"));

        assert_eq!(map_drag_result(DRAGDROP_S_DROP, DROPEFFECT_COPY), DragOutcome::Copied);
        assert_eq!(map_drag_result(DRAGDROP_S_DROP, DROPEFFECT_MOVE), DragOutcome::Moved);
        assert_eq!(map_drag_result(DRAGDROP_S_DROP, DROPEFFECT_LINK), DragOutcome::Linked);
        assert_eq!(map_drag_result(DRAGDROP_S_DROP, DROPEFFECT_COPY | DROPEFFECT_LINK), DragOutcome::Copied);
        assert_eq!(map_drag_result(DRAGDROP_S_DROP, DROPEFFECT_NONE), DragOutcome::Cancelled);
        assert_eq!(map_drag_result(DRAGDROP_S_CANCEL, DROPEFFECT_COPY), DragOutcome::Cancelled);
        assert_eq!(map_drag_result(E_FAIL, DROPEFFECT_NONE), DragOutcome::Failed);
    }

    #[test]
    fn empty_drags_cancel_cleanly_without_blocking() {
        assert_eq!(start_file_drag(&[]), DragOutcome::Cancelled);
        assert_eq!(start_text_drag(""), DragOutcome::Cancelled);
    }
}
