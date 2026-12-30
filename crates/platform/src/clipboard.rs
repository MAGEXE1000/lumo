//! Reading and writing the clipboard. Anything a password manager marks as secret is ignored.
use crate::image::Pixels;
use std::path::PathBuf;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetGUIThreadInfo, GetWindowRect, GetWindowThreadProcessId, GUITHREADINFO};

#[derive(Clone, Debug, PartialEq)]
pub enum Clip {
    Text(String),
    Files(Vec<String>),
    Image(Pixels),
    /// A picture as a PNG file has it, with whatever is transparent in it.
    Png(Vec<u8>),
}

struct Open;
impl Open {
    fn new(owner: isize) -> Option<Open> {
        // Another program may be holding it for a moment.
        for _ in 0..8 {
            if unsafe { OpenClipboard(Some(crate::util::hwnd(owner))) }.is_ok() {
                return Some(Open);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        None
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// The window that last put something in.
pub fn owner() -> isize {
    unsafe { GetClipboardOwner() }.map_or(0, crate::util::id)
}
/// The program that window belongs to, if it can be told.
pub fn owner_program() -> Option<String> {
    let h = unsafe { GetClipboardOwner() }.ok()?;
    crate::util::process_path(crate::wins::pid(h))
}
/// Ask to be told, through `WM_CLIPBOARDUPDATE`, when the clipboard changes.
pub fn watch(h: isize) {
    unsafe {
        let _ = AddClipboardFormatListener(crate::util::hwnd(h));
    }
}

/// Best desktop screen coordinates `(x, y)` for the origin of a newly copied item (for launching
/// the GPU clipboard copy-drop flight animation straight from where the user copied!).
/// Prefers the foreground window's active text caret (converted to screen coordinates and clamped
/// inside the window), falling back cleanly to the live cursor position.
pub fn copy_origin() -> (i32, i32) {
    unsafe {
        let fg = GetForegroundWindow();
        if !fg.is_invalid() {
            let tid = GetWindowThreadProcessId(fg, None);
            if tid != 0 {
                let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
                if GetGUIThreadInfo(tid, &mut info).is_ok() && !info.hwndCaret.is_invalid() {
                    let rc = info.rcCaret;
                    if rc.right > rc.left || rc.bottom > rc.top {
                        let mut pt = POINT {
                            x: (rc.left + rc.right) / 2,
                            y: (rc.top + rc.bottom) / 2,
                        };
                        if ClientToScreen(info.hwndCaret, &mut pt).as_bool() {
                            let mut wrc = RECT::default();
                            if GetWindowRect(fg, &mut wrc).is_ok()
                                && pt.x >= wrc.left
                                && pt.x <= wrc.right
                                && pt.y >= wrc.top
                                && pt.y <= wrc.bottom
                            {
                                return (pt.x, pt.y);
                            }
                        }
                    }
                }
            }
        }
    }
    crate::util::cursor()
}

/// More than this is not something to keep a note of.
const LONGEST: usize = 200_000;
/// Nor are more files than this. A part of them would look like all, and long lists take Windows ever longer.
const MOST_FILES: u32 = 2_000;
/// The name under which programs leave a picture as a PNG file.
const PNG: PCWSTR = w!("PNG");

/// Text in a block of memory that another program filled, with or without a zero at its end.
/// # Safety
/// `g` must be a live handle.
pub unsafe fn text_in(g: HGLOBAL) -> Option<String> {
    let b = unsafe { copy(g) }?;
    let t = crate::util::text(&b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>());
    (!t.trim().is_empty() && t.len() < LONGEST).then_some(t)
}
fn bytes(format: u32) -> Option<Vec<u8>> {
    unsafe { copy(HGLOBAL(GetClipboardData(format).ok()?.0)) }
}
unsafe fn copy(g: HGLOBAL) -> Option<Vec<u8>> {
    unsafe {
        let p = GlobalLock(g) as *const u8;
        if p.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(p, GlobalSize(g)).to_vec();
        let _ = GlobalUnlock(g);
        Some(v)
    }
}

pub fn read(owner: isize) -> Option<Clip> {
    read_changed(owner, &mut 0)
}

/// Several notifications may refer to the same clipboard contents. Check while
/// open, before copying or decoding a potentially large bitmap. Zero is unknown.
pub fn read_changed(owner: isize, last: &mut u32) -> Option<Clip> {
    unsafe {
        let _open = Open::new(owner)?;
        let sequence = GetClipboardSequenceNumber();
        if sequence != 0 && sequence == *last {
            return None;
        }
        let clip = read_open()?;
        *last = GetClipboardSequenceNumber();
        Some(clip)
    }
}

fn read_open() -> Option<Clip> {
    unsafe {
        let has = |f: u32| IsClipboardFormatAvailable(f).is_ok();
        for name in [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("Clipboard Viewer Ignore")] {
            if has(RegisterClipboardFormatW(name)) {
                return None;
            }
        }
        let history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if has(history) && bytes(history).is_some_and(|b| b.first() == Some(&0)) {
            return None;
        }
        if has(CF_HDROP.0 as u32) {
            let d = HDROP(GetClipboardData(CF_HDROP.0 as u32).ok()?.0);
            return Some(Clip::Files(dropped(d))).filter(|c| *c != Clip::Files(vec![]));
        }
        if has(CF_UNICODETEXT.0 as u32) {
            return text_in(HGLOBAL(GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?.0)).map(Clip::Text);
        }
        // The usual bitmap knows nothing of transparency.
        let png = RegisterClipboardFormatW(PNG);
        if let Some(b) = has(png).then(|| bytes(png)).flatten().filter(|b| b.starts_with(b"\x89PNG\r\n\x1a\n")) {
            return Some(Clip::Png(b));
        }
        if has(CF_DIB.0 as u32) {
            return dib(&bytes(CF_DIB.0 as u32)?).map(Clip::Image);
        }
        None
    }
}

/// Paths carried by a drag or a file copy; none if there are too many.
pub fn dropped(d: HDROP) -> Vec<String> {
    unsafe {
        let n = DragQueryFileW(d, u32::MAX, None);
        if n > MOST_FILES {
            return vec![];
        }
        (0..n)
            .map(|i| {
                let mut b = vec![0u16; DragQueryFileW(d, i, None) as usize + 1];
                DragQueryFileW(d, i, Some(&mut b));
                crate::util::text(&b)
            })
            .collect()
    }
}

/// A device-independent bitmap. GDI converts every variant for us.
fn dib(b: &[u8]) -> Option<Pixels> {
    unsafe {
        if b.len() < size_of::<BITMAPINFOHEADER>() {
            return None;
        }
        let h = std::ptr::read_unaligned(b.as_ptr() as *const BITMAPINFOHEADER);
        let (w, rows) = (h.biWidth, h.biHeight.unsigned_abs());
        if h.biSize < 40 || w <= 0 || rows == 0 || w > 20_000 || rows > 20_000 || !matches!(h.biBitCount, 8 | 16 | 24 | 32) {
            return None;
        }
        let colors = if h.biBitCount <= 8 {
            if h.biClrUsed > 0 {
                h.biClrUsed.min(256)
            } else {
                1 << h.biBitCount
            }
        } else {
            h.biClrUsed.min(256)
        };
        let masks = if h.biCompression == BI_BITFIELDS.0 && h.biSize == 40 { 12 } else { 0 };
        let start = h.biSize as usize + masks + colors as usize * 4;
        let stride = (w as usize * h.biBitCount as usize).div_ceil(32) * 4;
        if b.len() < start + stride * rows as usize {
            return None;
        }
        let dc = GetDC(None);
        let bmp = CreateDIBitmap(dc, Some(&h), CBM_INIT as u32, Some(b.as_ptr().add(start) as _), Some(b.as_ptr() as *const BITMAPINFO), DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let mut p = crate::image::from_hbitmap(bmp)?;
        let _ = DeleteObject(bmp.into());
        p.bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|q| q[3] = 255);
        Some(p)
    }
}

/// The picture on white paper, from the bottom row up.
fn as_dib(p: &Pixels) -> Vec<u8> {
    let h = BITMAPINFOHEADER { biSize: 40, biWidth: p.w as i32, biHeight: p.h as i32, biPlanes: 1, biBitCount: 32, ..Default::default() };
    let mut b = Vec::with_capacity(40 + p.bgra.len());
    b.extend_from_slice(unsafe { std::slice::from_raw_parts(&h as *const _ as *const u8, 40) });
    for row in p.bgra.chunks_exact(p.w as usize * 4).rev() {
        b.extend(row.as_chunks::<4>().0.iter().flat_map(|q| {
            let rest = 255 - q[3];
            [q[0].saturating_add(rest), q[1].saturating_add(rest), q[2].saturating_add(rest), 255]
        }));
    }
    b
}
fn put(format: u32, data: &[u8]) -> bool {
    unsafe {
        let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, data.len()) else { return false };
        let p = GlobalLock(g) as *mut u8;
        if p.is_null() {
            return false;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        let _ = GlobalUnlock(g);
        SetClipboardData(format, Some(HANDLE(g.0))).is_ok()
    }
}
pub fn write(owner: isize, c: &Clip) -> bool {
    unsafe {
        let Some(_open) = Open::new(owner) else { return false };
        let _ = EmptyClipboard();
        match c {
            Clip::Text(t) => put(CF_UNICODETEXT.0 as u32, &t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<_>>()),
            Clip::Files(f) => {
                // DROPFILES: offset 20, unicode names, a double zero at the end.
                let mut b = vec![0u8; 20];
                b[0] = 20;
                b[16] = 1;
                b.extend(f.iter().flat_map(|f| f.encode_utf16().chain([0])).chain([0]).flat_map(u16::to_le_bytes));
                put(CF_HDROP.0 as u32, &b)
            }
            Clip::Image(p) => put(CF_DIB.0 as u32, &as_dib(p)),
            // Both, because half of all programs know only one of them.
            Clip::Png(b) => {
                let plain = crate::image::decode(b, 0).is_ok_and(|p| put(CF_DIB.0 as u32, &as_dib(&p)));
                put(RegisterClipboardFormatW(PNG), b) || plain
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Persistent Clipboard History (`%LOCALAPPDATA%\Smooth\clipboard.json` + `clips\`).
// Bounded at 80 items and downscaled PNG thumbnails to keep memory strictly < 20 MB.
// ---------------------------------------------------------------------------

pub const MAX_HISTORY: usize = 80;
const THUMB_MAX_SIDE: u32 = 360;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryKind {
    Text { text: String },
    Url { url: String },
    Color { hex: String, raw: String },
    Image { path: String, w: u32, h: u32 },
    Files { paths: Vec<String> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryItem {
    pub id: u64,
    pub kind: HistoryKind,
    pub pinned: bool,
    /// UTC Unix seconds.
    pub at: i64,
}

impl HistoryItem {
    pub fn preview(&self) -> String {
        match &self.kind {
            HistoryKind::Text { text } => text.trim().lines().next().unwrap_or("").chars().take(120).collect(),
            HistoryKind::Url { url } => url.clone(),
            HistoryKind::Color { hex, .. } => hex.clone(),
            HistoryKind::Image { w, h, .. } => format!("Image ({w}×{h})"),
            HistoryKind::Files { paths } => {
                if paths.len() == 1 {
                    std::path::Path::new(&paths[0]).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| paths[0].clone())
                } else {
                    format!("{} files", paths.len())
                }
            }
        }
    }
}

/// Detect clean `#RRGGBB` / `#RGB` / `#RRGGBBAA` hex color strings.
pub fn parse_hex_color(s: &str) -> Option<String> {
    let t = s.trim();
    let hex = t.strip_prefix('#')?;
    if !matches!(hex.len(), 3 | 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if hex.len() == 3 {
        let mut out = String::with_capacity(7);
        out.push('#');
        for ch in hex.chars() {
            let up = ch.to_ascii_uppercase();
            out.push(up);
            out.push(up);
        }
        Some(out)
    } else {
        Some(format!("#{}", hex.to_ascii_uppercase()))
    }
}

fn is_url_text(s: &str) -> bool {
    let t = s.trim();
    !t.contains(char::is_whitespace) && (t.starts_with("https://") || t.starts_with("http://")) && t.len() >= 10
}

#[derive(Clone, Debug, Default)]
pub struct History {
    pub next_id: u64,
    pub items: Vec<HistoryItem>,
    path: PathBuf,
    clips_dir: PathBuf,
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn history_to_json(h: &History) -> String {
    let mut out = format!("{{\"next_id\":{},\"items\":[", h.next_id);
    for (idx, item) in h.items.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(&format!("{{\"id\":{},\"pinned\":{},\"at\":{},", item.id, item.pinned, item.at));
        match &item.kind {
            HistoryKind::Text { text } => out.push_str(&format!("\"kind\":\"text\",\"text\":{}", json_escape(text))),
            HistoryKind::Url { url } => out.push_str(&format!("\"kind\":\"url\",\"url\":{}", json_escape(url))),
            HistoryKind::Color { hex, raw } => out.push_str(&format!("\"kind\":\"color\",\"hex\":{},\"raw\":{}", json_escape(hex), json_escape(raw))),
            HistoryKind::Image { path, w, h } => out.push_str(&format!("\"kind\":\"image\",\"path\":{},\"w\":{w},\"h\":{h}", json_escape(path))),
            HistoryKind::Files { paths } => {
                out.push_str("\"kind\":\"files\",\"paths\":[");
                for (i, p) in paths.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&json_escape(p));
                }
                out.push(']');
            }
        }
        out.push('}');
    }
    out.push_str("]}");
    out
}

fn parse_json_str(s: &str, i: &mut usize) -> Option<String> {
    let b = s.as_bytes();
    while *i < b.len() && b[*i].is_ascii_whitespace() {
        *i += 1;
    }
    if *i >= b.len() || b[*i] != b'"' {
        return None;
    }
    *i += 1;
    let mut out = String::new();
    while *i < b.len() {
        match b[*i] {
            b'"' => {
                *i += 1;
                return Some(out);
            }
            b'\\' => {
                *i += 1;
                if *i >= b.len() {
                    return None;
                }
                match b[*i] {
                    b'"' => { out.push('"'); *i += 1; }
                    b'\\' => { out.push('\\'); *i += 1; }
                    b'/' => { out.push('/'); *i += 1; }
                    b'n' => { out.push('\n'); *i += 1; }
                    b'r' => { out.push('\r'); *i += 1; }
                    b't' => { out.push('\t'); *i += 1; }
                    b'u' if *i + 4 < b.len() => {
                        let hex = &s[*i + 1..*i + 5];
                        if let Ok(code) = u32::from_str_radix(hex, 16) {
                            if let Some(ch) = char::from_u32(code) {
                                out.push(ch);
                            }
                        }
                        *i += 5;
                    }
                    _ => { *i += 1; }
                }
            }
            _ => {
                let ch = s[*i..].chars().next()?;
                out.push(ch);
                *i += ch.len_utf8();
            }
        }
    }
    None
}

fn skip_ws(s: &str, i: &mut usize) {
    let b = s.as_bytes();
    while *i < b.len() && b[*i].is_ascii_whitespace() {
        *i += 1;
    }
}

fn parse_json_i64(s: &str, i: &mut usize) -> Option<i64> {
    skip_ws(s, i);
    let start = *i;
    let b = s.as_bytes();
    if *i < b.len() && b[*i] == b'-' {
        *i += 1;
    }
    while *i < b.len() && b[*i].is_ascii_digit() {
        *i += 1;
    }
    s[start..*i].parse().ok()
}

fn parse_json_bool(s: &str, i: &mut usize) -> Option<bool> {
    skip_ws(s, i);
    if s[*i..].starts_with("true") {
        *i += 4;
        Some(true)
    } else if s[*i..].starts_with("false") {
        *i += 5;
        Some(false)
    } else {
        None
    }
}

fn skip_json_value(s: &str, i: &mut usize) {
    skip_ws(s, i);
    let b = s.as_bytes();
    if *i >= b.len() {
        return;
    }
    match b[*i] {
        b'"' => { let _ = parse_json_str(s, i); }
        b'{' | b'[' => {
            let mut depth = 0i32;
            while *i < b.len() {
                match b[*i] {
                    b'"' => { let _ = parse_json_str(s, i); }
                    b'{' | b'[' => { depth += 1; *i += 1; }
                    b'}' | b']' => {
                        depth -= 1;
                        *i += 1;
                        if depth <= 0 {
                            return;
                        }
                    }
                    _ => { *i += 1; }
                }
            }
        }
        _ => {
            while *i < b.len() && !matches!(b[*i], b',' | b'}' | b']' | b' ' | b'\n' | b'\r' | b'\t') {
                *i += 1;
            }
        }
    }
}

fn history_from_json(s: &str) -> Option<History> {
    let mut h = History::default();
    let mut i = 0usize;
    skip_ws(s, &mut i);
    if s.as_bytes().get(i) != Some(&b'{') {
        return None;
    }
    i += 1;
    while i < s.len() {
        skip_ws(s, &mut i);
        if s.as_bytes().get(i) == Some(&b'}') {
            break;
        }
        if s.as_bytes().get(i) == Some(&b',') {
            i += 1;
            continue;
        }
        let key = parse_json_str(s, &mut i)?;
        skip_ws(s, &mut i);
        if s.as_bytes().get(i) != Some(&b':') {
            return None;
        }
        i += 1;
        match key.as_str() {
            "next_id" => h.next_id = parse_json_i64(s, &mut i).unwrap_or(1).max(1) as u64,
            "items" => {
                skip_ws(s, &mut i);
                if s.as_bytes().get(i) != Some(&b'[') {
                    return None;
                }
                i += 1;
                while i < s.len() {
                    skip_ws(s, &mut i);
                    if s.as_bytes().get(i) == Some(&b']') {
                        i += 1;
                        break;
                    }
                    if s.as_bytes().get(i) == Some(&b',') {
                        i += 1;
                        continue;
                    }
                    if s.as_bytes().get(i) != Some(&b'{') {
                        return None;
                    }
                    i += 1;
                    let (mut id, mut pinned, mut at) = (0u64, false, 0i64);
                    let (mut kind_name, mut text, mut url, mut hex, mut raw, mut path) = (String::new(), String::new(), String::new(), String::new(), String::new(), String::new());
                    let (mut w, mut hh) = (0u32, 0u32);
                    let mut paths = Vec::new();
                    while i < s.len() {
                        skip_ws(s, &mut i);
                        if s.as_bytes().get(i) == Some(&b'}') {
                            i += 1;
                            break;
                        }
                        if s.as_bytes().get(i) == Some(&b',') {
                            i += 1;
                            continue;
                        }
                        let fk = parse_json_str(s, &mut i)?;
                        skip_ws(s, &mut i);
                        if s.as_bytes().get(i) != Some(&b':') {
                            return None;
                        }
                        i += 1;
                        match fk.as_str() {
                            "id" => id = parse_json_i64(s, &mut i).unwrap_or(0).max(0) as u64,
                            "pinned" => pinned = parse_json_bool(s, &mut i).unwrap_or(false),
                            "at" => at = parse_json_i64(s, &mut i).unwrap_or(0),
                            "kind" => kind_name = parse_json_str(s, &mut i).unwrap_or_default(),
                            "text" => text = parse_json_str(s, &mut i).unwrap_or_default(),
                            "url" => url = parse_json_str(s, &mut i).unwrap_or_default(),
                            "hex" => hex = parse_json_str(s, &mut i).unwrap_or_default(),
                            "raw" => raw = parse_json_str(s, &mut i).unwrap_or_default(),
                            "path" => path = parse_json_str(s, &mut i).unwrap_or_default(),
                            "w" => w = parse_json_i64(s, &mut i).unwrap_or(0).max(0) as u32,
                            "h" => hh = parse_json_i64(s, &mut i).unwrap_or(0).max(0) as u32,
                            "paths" => {
                                skip_ws(s, &mut i);
                                if s.as_bytes().get(i) == Some(&b'[') {
                                    i += 1;
                                    while i < s.len() {
                                        skip_ws(s, &mut i);
                                        if s.as_bytes().get(i) == Some(&b']') {
                                            i += 1;
                                            break;
                                        }
                                        if s.as_bytes().get(i) == Some(&b',') {
                                            i += 1;
                                            continue;
                                        }
                                        if let Some(p) = parse_json_str(s, &mut i) {
                                            paths.push(p);
                                        } else {
                                            break;
                                        }
                                    }
                                }
                            }
                            _ => skip_json_value(s, &mut i),
                        }
                    }
                    let kind = match kind_name.as_str() {
                        "text" => Some(HistoryKind::Text { text }),
                        "url" => Some(HistoryKind::Url { url }),
                        "color" => Some(HistoryKind::Color { hex, raw }),
                        "image" => Some(HistoryKind::Image { path, w, h: hh }),
                        "files" => Some(HistoryKind::Files { paths }),
                        _ => None,
                    };
                    if let Some(kind) = kind {
                        h.items.push(HistoryItem { id, kind, pinned, at });
                    }
                }
            }
            _ => skip_json_value(s, &mut i),
        }
    }
    Some(h)
}

impl History {
    /// Load persisted clipboard history from `%LOCALAPPDATA%\Smooth\clipboard.json` (or `SMOOTH_HOME`).
    pub fn load() -> Self {
        let dir = crate::util::data_dir();
        Self::load_at(dir.join("clipboard.json"), dir.join("clips"))
    }

    pub fn load_at(path: PathBuf, clips_dir: PathBuf) -> Self {
        let mut h: Self = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| history_from_json(&s))
            .unwrap_or_default();
        h.path = path;
        h.clips_dir = clips_dir;
        if h.next_id == 0 {
            h.next_id = h.items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
        }
        h.trim();
        h
    }

    pub fn save(&self) {
        if self.path.as_os_str().is_empty() {
            return;
        }
        let json = history_to_json(self);
        let _ = smooth_core::store::write_atomic(&self.path, json.as_bytes());
    }

    /// Persist `clipboard.json` asynchronously on a short-lived worker thread so clipboard
    /// pins/deletes/clears never block the UI thread on disk I/O.
    pub fn save_async(&self) {
        if self.path.as_os_str().is_empty() {
            return;
        }
        let path = self.path.clone();
        let json = history_to_json(self);
        crate::util::thread("clip-save", move || {
            let _ = smooth_core::store::write_atomic(&path, json.as_bytes());
        });
    }

    fn trim(&mut self) {
        while self.items.len() > MAX_HISTORY {
            if let Some(pos) = self.items.iter().rposition(|i| !i.pinned) {
                let removed = self.items.remove(pos);
                self.remove_thumb(&removed);
            } else {
                break;
            }
        }
    }

    fn remove_thumb(&self, item: &HistoryItem) {
        if let HistoryKind::Image { path, .. } = &item.kind {
            if !self.clips_dir.as_os_str().is_empty() && std::path::Path::new(path).starts_with(&self.clips_dir) {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    /// Record a freshly captured `Clip` into history (deduplicated, preserving pinned state,
    /// saving downscaled PNG thumbnails to `%LOCALAPPDATA%\Smooth\clips\`), and persist.
    pub fn push_clip(&mut self, clip: Clip) -> Option<u64> {
        let kind = match clip {
            Clip::Text(text) => {
                let trimmed = text.trim();
                if trimmed.is_empty() {
                    return None;
                }
                if let Some(hex) = parse_hex_color(trimmed) {
                    HistoryKind::Color { hex, raw: trimmed.to_string() }
                } else if is_url_text(trimmed) {
                    HistoryKind::Url { url: trimmed.to_string() }
                } else {
                    HistoryKind::Text { text }
                }
            }
            Clip::Files(paths) => {
                if paths.is_empty() {
                    return None;
                }
                HistoryKind::Files { paths }
            }
            Clip::Image(p) => self.store_image(p)?,
            Clip::Png(bytes) => {
                let p = crate::image::decode(&bytes, THUMB_MAX_SIDE).ok()?;
                self.store_image(p)?
            }
        };
        let id = self.push_kind(kind);
        self.save();
        Some(id)
    }

    fn store_image(&self, pixels: Pixels) -> Option<HistoryKind> {
        let thumb = pixels.fit(THUMB_MAX_SIDE);
        let hash = crate::util::sha256(&thumb.bgra);
        let name = format!("{}.png", &hash[..16.min(hash.len())]);
        let _ = std::fs::create_dir_all(&self.clips_dir);
        let path = self.clips_dir.join(name);
        if !path.is_file() {
            crate::image::save_png(&path, &thumb).ok()?;
        }
        Some(HistoryKind::Image {
            path: path.to_string_lossy().into_owned(),
            w: thumb.w,
            h: thumb.h,
        })
    }

    fn push_kind(&mut self, kind: HistoryKind) -> u64 {
        let now = crate::util::now();
        if let Some(pos) = self.items.iter().position(|i| i.kind == kind) {
            let mut item = self.items.remove(pos);
            item.at = now;
            let id = item.id;
            self.items.insert(0, item);
            return id;
        }
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        self.items.insert(0, HistoryItem { id, kind, pinned: false, at: now });
        self.trim();
        id
    }

    pub fn toggle_pin(&mut self, id: u64) -> bool {
        let Some(item) = self.items.iter_mut().find(|i| i.id == id) else { return false };
        item.pinned ^= true;
        self.save();
        true
    }

    pub fn delete(&mut self, id: u64) -> bool {
        let Some(pos) = self.items.iter().position(|i| i.id == id) else { return false };
        let removed = self.items.remove(pos);
        self.remove_thumb(&removed);
        self.save();
        true
    }

    pub fn clear_unpinned(&mut self) {
        let mut removed = Vec::new();
        self.items.retain(|i| {
            if i.pinned {
                true
            } else {
                removed.push(i.clone());
                false
            }
        });
        for r in removed {
            self.remove_thumb(&r);
        }
        self.save();
    }

    /// Non-blocking UI-thread variants that mutate in memory immediately and flush `clipboard.json`
    /// on a background thread (zero UI stall when pinning/deleting/clearing).
    pub fn toggle_pin_async(&mut self, id: u64) -> bool {
        let Some(item) = self.items.iter_mut().find(|i| i.id == id) else { return false };
        item.pinned ^= true;
        self.save_async();
        true
    }

    pub fn delete_async(&mut self, id: u64) -> bool {
        let Some(pos) = self.items.iter().position(|i| i.id == id) else { return false };
        let removed = self.items.remove(pos);
        self.remove_thumb(&removed);
        self.save_async();
        true
    }

    pub fn clear_unpinned_async(&mut self) {
        let mut removed = Vec::new();
        self.items.retain(|i| {
            if i.pinned {
                true
            } else {
                removed.push(i.clone());
                false
            }
        });
        for r in removed {
            self.remove_thumb(&r);
        }
        self.save_async();
    }

    /// Restore `id` to the Windows clipboard (`owner` is our host HWND).
    pub fn copy_to_clipboard(&self, owner: isize, id: u64) -> bool {
        let Some(item) = self.items.iter().find(|i| i.id == id) else { return false };
        let clip = match &item.kind {
            HistoryKind::Text { text } => Clip::Text(text.clone()),
            HistoryKind::Url { url } => Clip::Text(url.clone()),
            HistoryKind::Color { raw, .. } => Clip::Text(raw.clone()),
            HistoryKind::Files { paths } => {
                let live: Vec<String> = paths.iter().filter(|p| std::path::Path::new(p).exists()).cloned().collect();
                if live.is_empty() {
                    return false;
                }
                Clip::Files(live)
            }
            HistoryKind::Image { path, .. } => match std::fs::read(path) {
                Ok(b) => Clip::Png(b),
                Err(_) => return false,
            },
        };
        write(owner, &clip)
    }

    /// Copy `id` to clipboard, restore focus to `prev_hwnd` (if valid), and send `Ctrl+V` asynchronously.
    pub fn paste_item(&self, owner: isize, id: u64, prev_hwnd: isize) -> bool {
        if !self.copy_to_clipboard(owner, id) {
            return false;
        }
        crate::util::thread("clip-paste", move || {
            if prev_hwnd != 0 && crate::wins::exists(prev_hwnd) {
                crate::wins::activate(prev_hwnd);
            }
            std::thread::sleep(std::time::Duration::from_millis(75));
            crate::keys::paste();
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transparent_pictures_lie_on_white() {
        // Clear, half red (premultiplied), solid blue, above a row of black.
        let top = [[0, 0, 0, 0], [0, 0, 128, 128], [255, 0, 0, 255]];
        let p = Pixels { w: 3, h: 2, bgra: top.into_iter().chain([[0, 0, 0, 255]; 3]).flatten().collect() };
        let back = dib(&as_dib(&p)).unwrap();
        let want = [[255, 255, 255, 255], [127, 127, 255, 255], [255, 0, 0, 255]];
        assert_eq!((back.w, back.h), (3, 2));
        assert_eq!(back.bgra, want.into_iter().chain([[0, 0, 0, 255]; 3]).flatten().collect::<Vec<u8>>());
    }
    #[test]
    fn many_files_are_kept_whole_or_not_at_all() {
        let kept = |n: u32| {
            let paths: Vec<String> = (0..n).map(|i| format!(r"C:\Trip\{i}.jpg")).collect();
            // DROPFILES, as in `write`.
            let mut b = vec![0u8; 20];
            b[0] = 20;
            b[16] = 1;
            b.extend(paths.iter().flat_map(|p| p.encode_utf16().chain([0])).chain([0]).flat_map(u16::to_le_bytes));
            unsafe {
                let g = GlobalAlloc(GMEM_FIXED, b.len()).unwrap();
                std::ptr::copy_nonoverlapping(b.as_ptr(), g.0 as *mut u8, b.len());
                let v = dropped(HDROP(g.0));
                let _ = GlobalFree(Some(g));
                (v == paths, v.len())
            }
        };
        assert_eq!(kept(800), (true, 800));
        assert_eq!(kept(MOST_FILES), (true, 2000));
        assert_eq!(kept(MOST_FILES + 1), (false, 0));
    }
    #[test]
    fn history_classifies_dedups_pins_persists_and_clears_unpinned() {
        let dir = std::env::temp_dir().join(format!("smooth-clip-hist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let json = dir.join("clipboard.json");
        let clips = dir.join("clips");
        let mut h = History::load_at(json.clone(), clips.clone());

        let id_url = h.push_clip(Clip::Text("https://smooth.app/docs".into())).unwrap();
        let id_col = h.push_clip(Clip::Text("#38bdf8".into())).unwrap();
        let id_txt = h.push_clip(Clip::Text("Hello Smooth".into())).unwrap();
        assert_eq!(h.items.len(), 3);
        assert!(matches!(h.items[0].kind, HistoryKind::Text { .. }));
        assert_eq!(h.items[1].kind, HistoryKind::Color { hex: "#38BDF8".into(), raw: "#38bdf8".into() });
        assert_eq!(h.items[2].kind, HistoryKind::Url { url: "https://smooth.app/docs".into() });

        // Re-pushing existing item moves it to front without duplicating.
        assert_eq!(h.push_clip(Clip::Text("#38bdf8".into())), Some(id_col));
        assert_eq!(h.items.len(), 3);
        assert_eq!(h.items[0].id, id_col);

        // Pin color, persist, reload, then clear unpinned.
        assert!(h.toggle_pin(id_col));
        let mut h2 = History::load_at(json, clips);
        assert_eq!(h2.items.len(), 3);
        assert!(h2.items.iter().find(|i| i.id == id_col).unwrap().pinned);
        assert!(h2.delete(id_url));
        assert_eq!(h2.items.len(), 2);
        h2.clear_unpinned();
        assert_eq!(h2.items.len(), 1);
        assert_eq!(h2.items[0].id, id_col);
        assert_ne!(id_txt, id_col);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_origin_returns_finite_desktop_coordinates() {
        let (x, y) = copy_origin();
        // Desktop virtual screen coordinates are always bounded well inside +/-65536 px.
        assert!(x.abs() < 65_536 && y.abs() < 65_536, "unexpected origin ({x}, {y})");
    }
}
