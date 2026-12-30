//! Notifications that other apps show.
use crate::sqlite::Db;
use crate::Post;
use smooth_core::looks::Looks;
use smooth_core::toast::{face_for, lines, link, Face};
use std::collections::HashSet;
use std::ffi::CStr;
use std::fs::File;
use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime};
use windows::core::*;
use windows::UI::Notifications::Management::*;
use windows::UI::Notifications::*;

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub id: u32,
    pub app: String,
    pub aumid: String,
    pub title: String,
    pub body: String,
    /// Seconds since 1970, UTC.
    pub at: i64,
    pub face: Option<Face>,
    /// Where a click leads, when the notification says so itself.
    pub link: Option<String>,
    /// Whether inline quick reply is supported (`<input type="text"` in toast XML or messaging app).
    pub can_reply: bool,
}

/// Result posted back after an asynchronous notification direct-reply attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyResult {
    pub note_id: u32,
    pub group_key: String,
    pub text: String,
    pub ok: bool,
    pub err: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Windows does not let us read them.
    Denied,
    /// Everything there is, and which of it is new.
    All(Vec<Note>, Vec<u32>),
}
#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    Look,
    Remove(u32),
    Clear,
}

/// The list that Windows itself keeps.
fn database() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\Windows\Notifications\wpndatabase.db"))
}
type Stamp = (u64, SystemTime);
/// Changes whenever a notification comes or goes, and costs next to nothing to ask for. The time in the
/// folder lags behind, only an open file tells the real one.
fn stamp() -> Option<(Stamp, Option<Stamp>)> {
    let of = |p: PathBuf| {
        let m = File::open(p).ok()?.metadata().ok()?;
        Some((m.len(), m.modified().ok()?))
    };
    let db = database()?;
    // New entries go to a second file first, which is not always there.
    Some((of(db.clone())?, of(db.with_extension("db-wal"))))
}

/// Read them from the list that Windows itself keeps. The official way to the words of a notification brings
/// some builds of Windows 11 down, along with whoever asked, as soon as there are three of them. It also leaves
/// out the pictures. `None` when the list cannot be read or looks different than expected. `known` are those
/// from the last time.
/// Whether toast XML contains an inline text reply `<input type="text" ...>` element or the
/// sender belongs to a supported messaging app.
pub fn supports_inline_reply(xml: &str, aumid: &str, app: &str) -> bool {
    let low_xml = xml.to_ascii_lowercase();
    if low_xml.contains("<input") && low_xml.contains("type=\"text\"") || low_xml.contains("type='text'") {
        return true;
    }
    if smooth_core::toast::is_messaging_app(aumid, app) {
        return true;
    }
    let hay = format!("{} {}", aumid.to_ascii_lowercase(), app.to_ascii_lowercase());
    ["yapfast", "vesktop", "equibop", "armcord"].iter().any(|k| hay.contains(k))
}

/// Extract deep-link URI from `<toast launch="...">`, `n.Tag`, or `n."Group"` when present
/// (supports `whatsapp://`, `discord://`, `tg://`, `msteams:`, `slack://`, plus standard protocol links).
fn extract_deep_link(xml: &str, tag: &str, group: &str) -> Option<String> {
    if let Some(l) = link(xml) {
        return Some(l);
    }
    let find_uri = |s: &str| -> Option<String> {
        let low = s.to_ascii_lowercase();
        for scheme in ["whatsapp://", "discord://", "tg://", "msteams://", "slack://"] {
            if let Some(idx) = low.find(scheme) {
                let tail = &s[idx..];
                let end = tail
                    .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '}' | ']'))
                    .unwrap_or(tail.len());
                let candidate = tail[..end].trim();
                if candidate.len() > scheme.len() {
                    return Some(candidate.to_string());
                }
            }
        }
        None
    };
    find_uri(xml).or_else(|| find_uri(tag)).or_else(|| find_uri(group))
}

fn read(ids: &[u32], known: &[Note]) -> Option<Vec<Note>> {
    const ONE: &CStr = c"SELECT n.Payload, h.PrimaryId, n.ArrivalTime, COALESCE(n.Tag, ''), COALESCE(n.\"Group\", '') FROM Notification n JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE n.Id = ?1 ORDER BY n.ArrivalTime DESC LIMIT 1";
    let db = Db::open(&database()?)?;
    let mut out = vec![];
    for id in ids {
        let Some([xml, sender, at, tag, group]) = db.rows(ONE, *id as i64)?.pop().and_then(|r| <[String; 5]>::try_from(r).ok()) else { continue };
        let mut lines = lines(&xml);
        let title = if lines.is_empty() { String::new() } else { lines.remove(0) };
        let app = known.iter().find(|n| n.aumid == sender).map_or_else(|| crate::apps::sender_name(&sender), |n| n.app.clone());
        let can_reply = supports_inline_reply(&xml, &sender, &app);
        out.push(Note {
            id: *id,
            app,
            face: face_for(&xml, &sender),
            aumid: sender,
            title,
            body: lines.join("\n"),
            at: at.parse::<i64>().unwrap_or(0) / 10_000_000 - 11_644_473_600,
            link: extract_deep_link(&xml, &tag, &group),
            can_reply,
        });
    }
    Some(out)
}
/// The official way, in case the other one stops working.
fn ask(n: &UserNotification) -> Result<Note> {
    // Windows does not say who sent it when the program was not installed as a package.
    let info = n.AppInfo().ok();
    let mut lines = vec![];
    for b in n.Notification()?.Visual()?.Bindings()? {
        for t in b.GetTextElements()? {
            let t = t.Text()?.to_string();
            if !t.trim().is_empty() {
                lines.push(t.trim().to_string());
            }
        }
    }
    let title = if lines.is_empty() { String::new() } else { lines.remove(0) };
    let app = info.as_ref().and_then(|i| i.DisplayInfo().ok()?.DisplayName().ok()).map(|s| s.to_string()).unwrap_or_default();
    let aumid = info.and_then(|i| i.AppUserModelId().ok()).map(|s| s.to_string()).unwrap_or_default();
    let can_reply = supports_inline_reply("", &aumid, &app);
    Ok(Note {
        id: n.Id()?,
        app,
        aumid,
        title,
        body: lines.join("\n"),
        at: n.CreationTime()?.UniversalTime / 10_000_000 - 11_644_473_600,
        face: None,
        link: None,
        can_reply,
    })
}

/// Removing or clearing a notification through the listener does not always take: Windows keeps handing
/// the same ones back, so they would reappear. We remember the ids the user got rid of and leave them out
/// until Windows drops them for good. `present` are the ids it lists now; `cleared` means the user just
/// cleared everything.
fn still_gone(gone: &mut HashSet<u32>, present: &[u32], cleared: bool) {
    if cleared {
        gone.extend(present.iter().copied());
    }
    // Once Windows forgets one, so do we, so a later notification may reuse its id.
    gone.retain(|id| present.contains(id));
}

pub fn start(post: Post<Event>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    crate::util::thread("notifications", move || {
        let Ok(l) = UserNotificationListener::Current() else { return post(Event::Denied) };
        let allowed = |s: Result<UserNotificationListenerAccessStatus>| s.is_ok_and(|s| s == UserNotificationListenerAccessStatus::Allowed);
        if !allowed(l.GetAccessStatus()) && !allowed(l.RequestAccessAsync().and_then(|a| a.join())) {
            post(Event::Denied);
        }
        let mut last: Vec<Note> = vec![];
        // What there was at the last look, words or not.
        let (mut looked, mut late): (Vec<u32>, u32) = (vec![], 0);
        let mut seen: Option<HashSet<u32>> = None;
        // The ones the user removed or cleared, kept out until Windows stops listing them.
        let mut gone: HashSet<u32> = HashSet::new();
        // Still to be done, if the look right after it fails.
        let (mut cleared, mut forced) = (false, false);
        let mut looks = Looks::default();
        loop {
            // The change event only works for packaged apps, so look every now and then. Every notification
            // there is costs several calls into another process, so ask first whether anything was written.
            match rx.recv_timeout(Duration::from_millis(1500)) {
                Ok(Cmd::Remove(id)) => {
                    let _ = l.RemoveNotification(id);
                    gone.insert(id);
                    forced = true;
                    looks.again();
                }
                Ok(Cmd::Clear) => {
                    let _ = l.ClearNotifications();
                    (cleared, forced) = (true, true);
                    looks.again();
                }
                Ok(Cmd::Look) => looks.again(),
                Err(RecvTimeoutError::Timeout) => {}
                Err(_) => break,
            }
            // Before the look: what is written during it counts for the next one.
            if !looks.due(stamp()) {
                continue;
            }
            if !allowed(l.GetAccessStatus()) {
                looks.again();
                continue;
            }
            let Ok(list) = l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.join()) else {
                looks.again();
                continue;
            };
            let ids: Vec<u32> = (&list).into_iter().filter_map(|n| n.Id().ok()).collect();
            still_gone(&mut gone, &ids, cleared);
            cleared = false;
            if !forced && seen.is_some() && ids.len() == looked.len() && ids.iter().all(|i| looked.contains(i)) {
                continue;
            }
            let mut now = match read(&ids, &last) {
                Some(v) => v,
                None if late < 5 => {
                    late += 1;
                    looks.again();
                    continue;
                }
                None => list.into_iter().filter_map(|n| ask(&n).ok()).collect(),
            };
            // One that is not written down yet is there the next time. If it never is, that is that.
            late = if now.len() < ids.len() && late < 5 { late + 1 } else { 0 };
            looked = if late == 0 {
                ids
            } else {
                looks.again();
                vec![]
            };
            forced = false;
            now.retain(|n| !n.title.is_empty() || !n.body.is_empty());
            // Leave out the ones the user got rid of, so a closed panel stays cleared.
            now.retain(|n| !gone.contains(&n.id));
            now.sort_by_key(|n| std::cmp::Reverse(n.at));
            let ids: HashSet<u32> = now.iter().map(|n| n.id).collect();
            // What was there before we started is not news.
            let new = seen.as_ref().map_or(vec![], |s| ids.difference(s).copied().collect());
            seen = Some(ids);
            if now != last {
                last = now.clone();
                post(Event::All(now, new));
            }
        }
    });
    tx
}

/// Precisely activate the app/conversation window corresponding to a notification `Note`.
/// Opens explicit notification URL/link first, else matches open windows by AUMID + sender/title,
/// else activates `shell:AppsFolder\<aumid>`.
pub fn activate_notification(aumid: &str, app_name: &str, title: &str, body: &str) -> bool {
    crate::wins::activate_notification(aumid, app_name, title, body)
}

/// Normalize sender/conversation names for accent-tolerant, punctuation-tolerant matching
/// (e.g. `"FIMEÑOS y Estaban"`, `"@Maya"`, `"Maya (2 messages)"`, `"#general"`).
fn sender_needles(sender: &str) -> Vec<String> {
    let raw = sender.trim();
    if raw.is_empty() {
        return Vec::new();
    }
    let clean = |s: &str| -> String {
        s.trim()
            .trim_start_matches(['@', '#', '•', '-', ' '])
            .split(" (")
            .next()
            .unwrap_or(s)
            .split(" · ")
            .next()
            .unwrap_or(s)
            .trim()
            .to_lowercase()
    };
    let mut out = Vec::new();
    let full = clean(raw);
    if full.chars().count() >= 2 {
        out.push(full.clone());
    }
    // Group notifications often format as "GroupName: SenderName" or "SenderName · GroupName"
    for sep in [": ", " - ", " | ", " in "] {
        if let Some((a, b)) = raw.split_once(sep) {
            for part in [clean(a), clean(b)] {
                if part.chars().count() >= 3 && !out.contains(&part) {
                    out.push(part);
                }
            }
        }
    }
    out
}

fn text_matches_sender(haystack: &str, sender: &str) -> bool {
    let needles = sender_needles(sender);
    if needles.is_empty() {
        return false;
    }
    let h = haystack.trim().to_lowercase();
    if h.is_empty() {
        return false;
    }
    for n in &needles {
        if h == *n || h.starts_with(n) || h.contains(n) {
            return true;
        }
        // Accent-folded fallback (e.g. "FIMEÑOS" vs "FIMENOS")
        let hf: String = h.chars().map(smooth_core::search::fold).collect();
        let nf: String = n.chars().map(smooth_core::search::fold).collect();
        if nf.chars().count() >= 3 && hf.contains(&nf) {
            return true;
        }
    }
    false
}

/// Check whether the currently open conversation header, window title, or composer placeholder
/// inside `hwnd` ALREADY matches `sender` (0 ms fast path + hard safety verification before reply).
fn active_conversation_matches(hwnd: isize, sender: &str) -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

    if hwnd == 0 || sender_needles(sender).is_empty() {
        return false;
    }
    let wt = crate::wins::title(hwnd);
    if text_matches_sender(&wt, sender) {
        return true;
    }

    let deadline = std::time::Instant::now() + Duration::from_millis(140);
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(uia): Result<IUIAutomation> = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) else {
            return false;
        };
        let hw = crate::util::hwnd(hwnd);
        let mut wr = RECT::default();
        if GetWindowRect(hw, &mut wr).is_err() {
            return false;
        }
        let win_w = (wr.right - wr.left).max(1) as f32;
        let win_h = (wr.bottom - wr.top).max(1) as f32;
        let Ok(root) = uia.ElementFromHandle(hw) else { return false };

        // 1. Check composer names first (Discord/Yapfast/Slack/Teams label the composer "Message @Maya" or "Message #channel"!)
        for ct in [UIA_EditControlTypeId, UIA_DocumentControlTypeId] {
            if std::time::Instant::now() >= deadline {
                break;
            }
            let Ok(cond) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(ct.0)) else { continue };
            let Ok(list) = root.FindAll(TreeScope_Descendants, &cond) else { continue };
            for i in 0..list.Length().unwrap_or(0).min(32) {
                let Ok(el) = list.GetElement(i) else { continue };
                let name = el.CurrentName().map(|s| s.to_string()).unwrap_or_default();
                let Ok(er) = el.CurrentBoundingRectangle() else { continue };
                let rel_y = (er.top - wr.top) as f32 / win_h;
                if rel_y >= 0.45 && !is_search_or_filter_input(&name.to_ascii_lowercase(), "") && text_matches_sender(&name, sender) {
                    return true;
                }
            }
        }

        // 2. Check the active chat header (top-right conversation pane: x >= 26% of width, y <= 24% of height).
        for ct in [UIA_TextControlTypeId, UIA_ButtonControlTypeId, UIA_HeaderControlTypeId, UIA_HeaderItemControlTypeId] {
            if std::time::Instant::now() >= deadline {
                break;
            }
            let Ok(cond) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(ct.0)) else { continue };
            let Ok(list) = root.FindAll(TreeScope_Descendants, &cond) else { continue };
            for i in 0..list.Length().unwrap_or(0).min(70) {
                if std::time::Instant::now() >= deadline {
                    break;
                }
                let Ok(el) = list.GetElement(i) else { continue };
                let Ok(er) = el.CurrentBoundingRectangle() else { continue };
                let rel_x = (er.left - wr.left) as f32 / win_w;
                let rel_y = (er.top - wr.top) as f32 / win_h;
                // Strictly inside the main conversation header area (NOT the left chat sidebar!).
                if rel_x >= 0.25 && (0.01..=0.24).contains(&rel_y) && (er.right - er.left) >= 24 {
                    let name = el.CurrentName().map(|s| s.to_string()).unwrap_or_default();
                    if text_matches_sender(&name, sender) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Fast bounded (`<= 220 ms`) UIA conversation focuser: jumps directly to `sender`'s chat inside
/// WhatsApp, Discord, Yapfast, Telegram, Teams, or Slack by matching left-sidebar `ListItem` /
/// `TreeItem` / `Button` entries and invoking `SelectionItemPattern::Select` or `InvokePattern::Invoke`.
/// Returns `true` when the active conversation is confirmed to match `sender`.
pub fn focus_conversation(hwnd: isize, sender: &str) -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

    if hwnd == 0 || sender_needles(sender).is_empty() {
        return false;
    }
    // 0 ms fast path: active chat already matches sender!
    if active_conversation_matches(hwnd, sender) {
        return true;
    }

    let deadline = std::time::Instant::now() + Duration::from_millis(220);
    let mut clicked = false;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(uia): Result<IUIAutomation> = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) else {
            return false;
        };
        let hw = crate::util::hwnd(hwnd);
        let mut wr = RECT::default();
        if GetWindowRect(hw, &mut wr).is_err() {
            return false;
        }
        let win_w = (wr.right - wr.left).max(1) as f32;
        let Ok(root) = uia.ElementFromHandle(hw) else { return false };

        let mut best: Option<(i32, IUIAutomationElement)> = None;
        for ct in [UIA_ListItemControlTypeId, UIA_TreeItemControlTypeId, UIA_ButtonControlTypeId, UIA_HyperlinkControlTypeId] {
            if std::time::Instant::now() >= deadline {
                break;
            }
            let Ok(cond) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(ct.0)) else { continue };
            let Ok(list) = root.FindAll(TreeScope_Descendants, &cond) else { continue };
            for i in 0..list.Length().unwrap_or(0).min(120) {
                if std::time::Instant::now() >= deadline {
                    break;
                }
                let Ok(el) = list.GetElement(i) else { continue };
                let name = el.CurrentName().map(|s| s.to_string()).unwrap_or_default();
                if name.is_empty() || !text_matches_sender(&name, sender) {
                    continue;
                }
                let Ok(er) = el.CurrentBoundingRectangle() else { continue };
                let w = er.right - er.left;
                let h = er.bottom - er.top;
                if w < 24 || h < 14 {
                    continue;
                }
                let rel_x = (er.left - wr.left) as f32 / win_w;
                // Prefer left-sidebar conversation list items (rel_x <= 0.45).
                let mut score = if rel_x <= 0.45 { 100 } else { 20 };
                if ct == UIA_ListItemControlTypeId || ct == UIA_TreeItemControlTypeId {
                    score += 40;
                }
                let name_low = name.trim().to_lowercase();
                if sender_needles(sender).iter().any(|n| name_low.starts_with(n)) {
                    score += 35;
                }
                if best.as_ref().is_none_or(|(bs, _)| score > *bs) {
                    best = Some((score, el));
                }
            }
        }

        if let Some((_, item)) = best {
            if let Ok(sel) = item.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
                if sel.Select().is_ok() {
                    clicked = true;
                }
            }
            if !clicked {
                if let Ok(inv) = item.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                    if inv.Invoke().is_ok() {
                        clicked = true;
                    }
                }
            }
            if !clicked {
                let _ = item.SetFocus();
                send_vk(windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN.0, false);
                clicked = true;
            }
        }
    }

    if clicked {
        // Give the chat app a brief moment to switch its active pane and verify the header.
        for _ in 0..4 {
            std::thread::sleep(Duration::from_millis(45));
            if active_conversation_matches(hwnd, sender) {
                return true;
            }
        }
    }
    active_conversation_matches(hwnd, sender)
}

/// Convenience helper for activating a captured `Note` directly and jumping straight to the
/// exact sender/group conversation inside WhatsApp, Discord, Yapfast, Telegram, Teams, or Slack.
pub fn activate_note(note: &Note) -> bool {
    if let Some(l) = note.link.as_deref().filter(|s| !s.trim().is_empty()) {
        if crate::util::open(l) {
            return true;
        }
    }
    let ok = activate_notification(&note.aumid, &note.app, &note.title, &note.body);
    if ok && note.can_reply && !note.title.trim().is_empty() {
        let sender = note.title.clone();
        let note_clone = note.clone();
        crate::util::thread("notify-focus-chat", move || {
            for _ in 0..8 {
                let fg = crate::wins::foreground();
                if foreground_matches_note(fg, &note_clone) {
                    let _ = focus_conversation(fg, &sender);
                    break;
                }
                std::thread::sleep(Duration::from_millis(45));
            }
        });
    }
    ok
}

fn is_search_or_filter_input(name_low: &str, auto_low: &str) -> bool {
    [
        "search",
        "find a channel",
        "find or start",
        "filter",
        "buscar",
        "rechercher",
        "suchen",
        "address",
        "url",
        "location",
    ]
    .iter()
    .any(|k| name_low.contains(k) || auto_low.contains(k))
}

fn score_composer_input(name_low: &str, auto_low: &str, win_rect: windows::Win32::Foundation::RECT, el_rect: windows::Win32::Foundation::RECT) -> i32 {
    if is_search_or_filter_input(name_low, auto_low) {
        return i32::MIN;
    }
    let w = el_rect.right - el_rect.left;
    let h = el_rect.bottom - el_rect.top;
    if w < 60 || h < 14 {
        return i32::MIN;
    }
    let win_h = (win_rect.bottom - win_rect.top).max(1) as f32;
    let rel_y = (el_rect.top - win_rect.top) as f32 / win_h;
    // Reject inputs at the very top bar (usually search/title inputs).
    if rel_y < 0.25 {
        return i32::MIN;
    }
    let mut score = (rel_y * 100.0) as i32;
    if [
        "message",
        "type a message",
        "write a message",
        "reply",
        "send a message",
        "mensaje",
        "escribe",
        "chat",
        "composer",
        "input",
    ]
    .iter()
    .any(|k| name_low.contains(k) || auto_low.contains(k))
    {
        score += 80;
    }
    if w >= 200 {
        score += 20;
    }
    score
}

fn foreground_matches_note(fg: isize, note: &Note) -> bool {
    if fg == 0 {
        return false;
    }
    let wins = crate::wins::Lister::default().list();
    let Some(w) = wins.into_iter().find(|w| w.hwnd == fg) else {
        return false;
    };
    let note_alias = crate::wins::canonical_media_alias(&note.aumid);
    let app_alias = crate::wins::canonical_media_alias(&note.app);
    let w_exe = crate::wins::canonical_media_alias(&w.exe);
    let w_aumid = crate::wins::canonical_media_alias(&w.aumid);
    if !note.aumid.is_empty() && w.aumid.eq_ignore_ascii_case(&note.aumid) {
        return true;
    }
    if !note_alias.is_empty() && (note_alias == w_exe || note_alias == w_aumid) {
        return true;
    }
    if !app_alias.is_empty() && (app_alias == w_exe || app_alias == w_aumid) {
        return true;
    }
    let app_low = note.app.trim().to_ascii_lowercase();
    !app_low.is_empty() && (w.title.to_ascii_lowercase().contains(&app_low) || w.exe.to_ascii_lowercase().contains(&app_low))
}

fn send_vk(vk: u16, ctrl: bool) {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let key = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                ..Default::default()
            },
        },
    };
    let mut seq = Vec::with_capacity(4);
    if ctrl {
        seq.push(key(VK_CONTROL.0, false));
    }
    seq.push(key(vk, false));
    seq.push(key(vk, true));
    if ctrl {
        seq.push(key(VK_CONTROL.0, true));
    }
    unsafe {
        let _ = SendInput(&seq, size_of::<INPUT>() as i32);
    }
}

fn send_reply_sync(note: &Note, text: &str) -> std::result::Result<(), String> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_RETURN;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

    let msg = text.trim();
    if msg.is_empty() {
        return Err("Reply is empty".into());
    }

    // Activate target messaging app window first (never send keystrokes blindly).
    if let Some(l) = note.link.as_deref().filter(|s| !s.trim().is_empty()) {
        let _ = crate::util::open(l);
    } else if !activate_notification(&note.aumid, &note.app, &note.title, &note.body) {
        return Err("Could not open app window".into());
    }

    // Wait briefly (up to 650 ms) for the target app window to reach foreground.
    let mut target_hwnd = 0isize;
    for _ in 0..13 {
        let fg = crate::wins::foreground();
        if foreground_matches_note(fg, note) {
            target_hwnd = fg;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if target_hwnd == 0 {
        return Err("Open app to finish reply".into());
    }

    // HARD SAFETY GATE: focus & verify the exact sender/group conversation BEFORE ever touching the composer!
    let sender_label = note.title.trim();
    if !sender_label.is_empty() && !focus_conversation(target_hwnd, sender_label) {
        return Err(format!("Open chat with {sender_label} to send"));
    }

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            .map_err(|_| "UI Automation unavailable".to_string())?;
        let hw = crate::util::hwnd(target_hwnd);
        let mut wr = RECT::default();
        if GetWindowRect(hw, &mut wr).is_err() {
            return Err("Open app to finish reply".into());
        }
        let root = uia.ElementFromHandle(hw).map_err(|_| "Open app to finish reply".to_string())?;

        // Find the bottom-most message composer (`Edit` or `Document` with chat semantics), skipping search boxes.
        let mut best: Option<(i32, IUIAutomationElement)> = None;
        for ct in [UIA_EditControlTypeId, UIA_DocumentControlTypeId] {
            let Ok(cond) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(ct.0)) else { continue };
            let Ok(list) = root.FindAll(TreeScope_Descendants, &cond) else { continue };
            let count = list.Length().unwrap_or(0).min(48);
            for i in 0..count {
                let Ok(el) = list.GetElement(i) else { continue };
                let name_low = el.CurrentName().map(|s| s.to_string().to_ascii_lowercase()).unwrap_or_default();
                let auto_low = el.CurrentAutomationId().map(|s| s.to_string().to_ascii_lowercase()).unwrap_or_default();
                let Ok(er) = el.CurrentBoundingRectangle() else { continue };
                let mut score = score_composer_input(&name_low, &auto_low, wr, er);
                if score > 0 && !sender_label.is_empty() && text_matches_sender(&name_low, sender_label) {
                    score += 120;
                }
                if score > 0 && best.as_ref().is_none_or(|(bs, _)| score > *bs) {
                    best = Some((score, el));
                }
            }
        }

        let Some((_, composer)) = best else {
            return Err(if sender_label.is_empty() {
                "Open chat to send reply".into()
            } else {
                format!("Open chat with {sender_label} to send")
            });
        };

        // Final foreground & exact-chat verification right before sending!
        if crate::wins::foreground() != target_hwnd {
            return Err("Open app to finish reply".into());
        }
        if !sender_label.is_empty() && !active_conversation_matches(target_hwnd, sender_label) {
            return Err(format!("Open chat with {sender_label} to send"));
        }

        if composer.SetFocus().is_err() {
            return Err("Open chat to send reply".into());
        }
        std::thread::sleep(Duration::from_millis(35));

        let mut inserted = false;
        if let Ok(vp) = composer.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
            if vp.SetValue(&BSTR::from(msg)).is_ok() {
                inserted = true;
            }
        }
        if !inserted {
            // Transient clipboard paste preserving previous clipboard contents when available.
            let prev = crate::clipboard::read(0);
            let _ = crate::clipboard::write(0, &crate::clipboard::Clip::Text(msg.to_string()));
            std::thread::sleep(Duration::from_millis(25));
            if crate::wins::foreground() != target_hwnd {
                if let Some(old) = prev {
                    let _ = crate::clipboard::write(0, &old);
                }
                return Err("Open app to finish reply".into());
            }
            send_vk(b'V' as u16, true);
            std::thread::sleep(Duration::from_millis(45));
            if let Some(old) = prev {
                let _ = crate::clipboard::write(0, &old);
            }
        }

        if crate::wins::foreground() != target_hwnd {
            return Err("Open app to finish reply".into());
        }
        send_vk(VK_RETURN.0, false);
        Ok(())
    }
}

/// Send an inline quick reply to a messaging notification off the UI thread.
/// Verifies foreground ownership of the target app before typing and never sends keystrokes to an unrelated window.
pub fn send_reply_async(note: Note, group_key: String, text: String, post: Post<ReplyResult>) {
    crate::util::thread("notify-reply", move || {
        let note_id = note.id;
        match send_reply_sync(&note, &text) {
            Ok(()) => post(ReplyResult { note_id, group_key, text, ok: true, err: None }),
            Err(e) => post(ReplyResult { note_id, group_key, text, ok: false, err: Some(e) }),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleared_notifications_stay_gone_until_windows_drops_them() {
        let mut gone = HashSet::new();
        // The user clears while 1, 2 and 3 are listed: all are remembered.
        still_gone(&mut gone, &[1, 2, 3], true);
        assert_eq!(gone, HashSet::from([1, 2, 3]));
        // Windows keeps handing the same ones back: still left out, so the reopened panel is empty.
        still_gone(&mut gone, &[3, 2, 1], false);
        assert_eq!(gone, HashSet::from([1, 2, 3]));
        // Windows finally drops 2: forgotten, the other two stay out.
        still_gone(&mut gone, &[1, 3], false);
        assert_eq!(gone, HashSet::from([1, 3]));
        // A genuinely new notification is not held back.
        still_gone(&mut gone, &[1, 3, 4], false);
        assert!(!gone.contains(&4));
        // Once they all leave, nothing is remembered and an id may be reused.
        still_gone(&mut gone, &[], false);
        assert!(gone.is_empty());
    }

    #[test]
    fn one_removed_notification_does_not_come_back() {
        // The user dismissed 7 while 7 and 8 were listed.
        let mut gone = HashSet::from([7]);
        still_gone(&mut gone, &[7, 8], false);
        assert!(gone.contains(&7), "held back while Windows still lists it");
        still_gone(&mut gone, &[8], false);
        assert!(gone.is_empty(), "forgotten once Windows drops it");
    }

    #[test]
    fn inline_reply_support_and_composer_scoring_skip_search_boxes() {
        assert!(supports_inline_reply(r#"<toast><actions><input id="tb" type="text"/></actions></toast>"#, "App", "App"));
        assert!(supports_inline_reply("", "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", "WhatsApp"));
        assert!(supports_inline_reply("", "yapfast", "Yapfast"));
        assert!(!supports_inline_reply("<toast><visual></visual></toast>", "Microsoft.Windows.Shell", "Windows Security"));

        let win = windows::Win32::Foundation::RECT { left: 0, top: 0, right: 1200, bottom: 900 };
        let top_search = windows::Win32::Foundation::RECT { left: 20, top: 40, right: 260, bottom: 76 };
        let msg_box = windows::Win32::Foundation::RECT { left: 320, top: 820, right: 1120, bottom: 870 };
        assert_eq!(score_composer_input("find a channel", "", win, top_search), i32::MIN);
        assert_eq!(score_composer_input("search chats", "", win, msg_box), i32::MIN);
        assert!(score_composer_input("message #general", "chat-input", win, msg_box) > 150);

        // Sender & deep-link matching (accent-tolerant + group titles)
        assert!(text_matches_sender("FIMEÑOS y Estaban · 12:30", "FIMENOS y Estaban"));
        assert!(text_matches_sender("Message @Maya", "Maya"));
        assert!(!text_matches_sender("Message @Alex", "Maya"));
        assert_eq!(
            extract_deep_link(r#"<toast launch="whatsapp://send?phone=12345"></toast>"#, "", "").as_deref(),
            Some("whatsapp://send?phone=12345")
        );
    }
}
