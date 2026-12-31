//! Notifications that other apps show.
use crate::sqlite::Db;
use crate::Post;
use lumo_core::looks::Looks;
use lumo_core::toast::{face_for, lines, link, Face};
use std::collections::{HashMap, HashSet};
use std::ffi::CStr;
use std::fs::File;
use std::path::PathBuf;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime};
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

/// Returns `true` for empty, whitespace-only, or hidden system/progress shell ghosts that should
/// never inflate notification counts or appear as blank cards in Lumo.
pub fn is_ghost_notification(n: &Note) -> bool {
    let title = n.title.trim();
    let body = n.body.trim();
    if title.is_empty() && body.is_empty() {
        return true;
    }
    let aumid = n.aumid.trim().to_ascii_lowercase();
    let app = n.app.trim().to_ascii_lowercase();
    // Filter silent Windows system/progress shells that leave headless toast records in wpndatabase.
    if title.is_empty()
        && body.chars().all(|c| c.is_ascii_digit() || matches!(c, '%' | '.' | ' ' | '-' | '/'))
    {
        return true;
    }
    if (aumid.contains("windows.systemtoast.bgtask")
        || aumid.contains("windows.systemtoast.printnotification")
        || aumid.contains("microsoft.windows.shellexperiencehost"))
        && body.is_empty()
        && (title.is_empty() || title.eq_ignore_ascii_case(&app))
    {
        return true;
    }
    false
}

/// Filter a notification slice in-place, removing ghost/empty entries and duplicate IDs.
pub fn filter_visible_notes(notes: &mut Vec<Note>) {
    let mut seen_ids = HashSet::with_capacity(notes.len());
    notes.retain(|n| !is_ghost_notification(n) && seen_ids.insert(n.id));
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
        out.push(Note {
            id: *id,
            app,
            face: face_for(&xml, &sender),
            aumid: sender,
            title,
            body: lines.join("\n"),
            at: at.parse::<i64>().unwrap_or(0) / 10_000_000 - 11_644_473_600,
            link: extract_deep_link(&xml, &tag, &group),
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
    Ok(Note {
        id: n.Id()?,
        app,
        aumid,
        title,
        body: lines.join("\n"),
        at: n.CreationTime()?.UniversalTime / 10_000_000 - 11_644_473_600,
        face: None,
        link: None,
    })
}

/// Content fingerprint used alongside notification IDs so a dismissed notification can never
/// boomerang if Windows re-emits the same toast with a new ID or lags WAL flushing.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct NoteSig {
    aumid: String,
    title: String,
    body: String,
    at: i64,
}

impl NoteSig {
    fn of(n: &Note) -> Self {
        Self {
            aumid: n.aumid.to_ascii_lowercase(),
            title: n.title.clone(),
            body: n.body.clone(),
            at: n.at,
        }
    }
}

/// Minimum time a dismissed notification ID or content signature stays suppressed even across
/// transient empty polls or Windows WAL flush races.
const TOMBSTONE_HOLD: Duration = Duration::from_secs(30);

/// Tracks dismissed notification IDs and content signatures so neither single dismiss nor
/// Clear-all can ever resurrect a notification on the next `UserNotificationListener` or
/// `wpndatabase.db` poll.
#[derive(Default)]
struct Tombstones {
    ids: HashMap<u32, Instant>,
    sigs: HashMap<NoteSig, Instant>,
}

impl Tombstones {
    fn dismiss_id(&mut self, id: u32, known: &[Note], now: Instant) {
        self.ids.insert(id, now);
        if let Some(n) = known.iter().find(|n| n.id == id) {
            self.sigs.insert(NoteSig::of(n), now);
        }
    }

    fn clear_all(&mut self, known: &[Note], present_ids: &[u32], now: Instant) {
        for n in known {
            self.ids.insert(n.id, now);
            self.sigs.insert(NoteSig::of(n), now);
        }
        for &id in present_ids {
            self.ids.insert(id, now);
        }
    }

    /// Reconcile against the current authoritative `present` IDs from `UserNotificationListener`.
    /// Entries remain suppressed while Windows still reports the ID (even beyond 30s) AND for at
    /// least `TOMBSTONE_HOLD` (30s) after dismissal so transient empty/partial reads never wipe
    /// tombstones prematurely!
    fn reconcile(&mut self, present: &[u32], cleared: bool, now: Instant) {
        if cleared {
            for &id in present {
                self.ids.insert(id, now);
            }
        }
        self.ids.retain(|id, at| present.contains(id) || now.saturating_duration_since(*at) < TOMBSTONE_HOLD);
        self.sigs.retain(|_, at| now.saturating_duration_since(*at) < TOMBSTONE_HOLD);
    }

    fn is_suppressed(&self, n: &Note) -> bool {
        self.ids.contains_key(&n.id) || self.sigs.contains_key(&NoteSig::of(n))
    }

    fn filter(&self, notes: &mut Vec<Note>) {
        notes.retain(|n| !self.is_suppressed(n));
    }
}

fn remove_from_listener(l: &UserNotificationListener, id: u32) {
    if l.RemoveNotification(id).is_err() {
        std::thread::sleep(Duration::from_millis(25));
        let _ = l.RemoveNotification(id);
    }
}

fn clear_listener(l: &UserNotificationListener, ids: &[u32]) {
    if l.ClearNotifications().is_err() {
        std::thread::sleep(Duration::from_millis(25));
        let _ = l.ClearNotifications();
    }
    // Some Windows 11 builds leave stubborn notifications behind after `ClearNotifications()`;
    // explicitly remove each known id as belt-and-suspenders.
    for &id in ids {
        let _ = l.RemoveNotification(id);
    }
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
        // Tombstones (id + content signature) kept alive for >= 30s and until Windows drops the id.
        let mut gone = Tombstones::default();
        // Still to be done, if the look right after it fails.
        let (mut cleared, mut forced) = (false, false);
        let mut looks = Looks::default();
        loop {
            // The change event only works for packaged apps, so look every now and then. Every notification
            // there is costs several calls into another process, so ask first whether anything was written.
            match rx.recv_timeout(Duration::from_millis(1500)) {
                Ok(cmd) => {
                    // Drain any rapid queued commands (e.g. dismissing several cards quickly) before polling.
                    let mut batch = vec![cmd];
                    while let Ok(next) = rx.try_recv() {
                        batch.push(next);
                    }
                    let mut emit_now = false;
                    for c in batch {
                        match c {
                            Cmd::Remove(id) => {
                                let now_t = Instant::now();
                                gone.dismiss_id(id, &last, now_t);
                                remove_from_listener(&l, id);
                                let before = last.len();
                                gone.filter(&mut last);
                                if last.len() != before {
                                    emit_now = true;
                                }
                                forced = true;
                                looks.again();
                            }
                            Cmd::Clear => {
                                let now_t = Instant::now();
                                let mut all_ids: Vec<u32> = last.iter().map(|n| n.id).collect();
                                for &id in &looked {
                                    if !all_ids.contains(&id) {
                                        all_ids.push(id);
                                    }
                                }
                                if let Ok(list) = l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.join()) {
                                    for n in &list {
                                        if let Ok(id) = n.Id() {
                                            if !all_ids.contains(&id) {
                                                all_ids.push(id);
                                            }
                                        }
                                    }
                                }
                                gone.clear_all(&last, &all_ids, now_t);
                                clear_listener(&l, &all_ids);
                                if !last.is_empty() {
                                    last.clear();
                                    emit_now = true;
                                }
                                (cleared, forced) = (true, true);
                                looks.again();
                            }
                            Cmd::Look => looks.again(),
                        }
                    }
                    if emit_now {
                        seen = Some(last.iter().map(|n| n.id).collect());
                        post(Event::All(last.clone(), vec![]));
                    }
                }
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
            let now_t = Instant::now();
            gone.reconcile(&ids, cleared, now_t);
            if cleared {
                // Ensure any late straggler still present right after Clear also gets removed from listener.
                for &id in &ids {
                    let _ = l.RemoveNotification(id);
                }
            }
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
            filter_visible_notes(&mut now);
            // Leave out every dismissed/cleared notification by ID AND content signature!
            gone.filter(&mut now);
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
        let hf: String = h.chars().map(lumo_core::search::fold).collect();
        let nf: String = n.chars().map(lumo_core::search::fold).collect();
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

fn is_messaging_app(aumid: &str, app: &str) -> bool {
    if lumo_core::toast::is_messaging_app(aumid, app) {
        return true;
    }
    let hay = format!("{} {}", aumid.to_ascii_lowercase(), app.to_ascii_lowercase());
    ["yapfast", "vesktop", "equibop", "armcord"].iter().any(|k| hay.contains(k))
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
    if ok && is_messaging_app(&note.aumid, &note.app) && !note.title.trim().is_empty() {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u32, title: &str, body: &str, at: i64) -> Note {
        Note {
            id,
            app: "WhatsApp".into(),
            aumid: "5319275A.WhatsAppDesktop!App".into(),
            title: title.into(),
            body: body.into(),
            at,
            face: None,
            link: None,
        }
    }

    #[test]
    fn ghost_notification_filter_strips_empty_and_progress_shells() {
        let mut list = vec![
            note(1, "   ", "", 100),
            note(2, "", "45%", 101),
            Note {
                id: 3,
                app: "Shell".into(),
                aumid: "Windows.SystemToast.BgTask".into(),
                title: "".into(),
                body: "".into(),
                at: 102,
                face: None,
                link: None,
            },
            note(4, "Maya", "Hey!", 103),
            note(4, "Maya", "Duplicate ID", 104),
        ];
        filter_visible_notes(&mut list);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, 4);
    }

    #[test]
    fn single_dismiss_never_boomerangs_on_transient_empty_or_reassigned_id() {
        let t0 = Instant::now();
        let mut tomb = Tombstones::default();
        let n7 = note(7, "Maya", "See you at 5", 1_700_000_000);
        let n8 = note(8, "Alex", "Ready?", 1_700_000_010);
        tomb.dismiss_id(7, &[n7.clone(), n8.clone()], t0);

        // Windows still lists 7 on rapid re-poll -> filtered out.
        tomb.reconcile(&[7, 8], false, t0 + Duration::from_secs(1));
        let mut polled = vec![n7.clone(), n8.clone()];
        tomb.filter(&mut polled);
        assert_eq!(polled.iter().map(|n| n.id).collect::<Vec<_>>(), vec![8]);

        // Transient empty poll (e.g. WAL lag / listener hiccup) must NOT wipe the tombstone early!
        tomb.reconcile(&[], false, t0 + Duration::from_secs(2));
        let mut reappeared = vec![n7.clone(), n8.clone()];
        tomb.filter(&mut reappeared);
        assert_eq!(reappeared.iter().map(|n| n.id).collect::<Vec<_>>(), vec![8]);

        // Same content re-emitted under a brand new ID within 30s -> still suppressed by signature!
        let mut reassigned = vec![note(99, "Maya", "See you at 5", 1_700_000_000), n8.clone()];
        tomb.filter(&mut reassigned);
        assert_eq!(reassigned.iter().map(|n| n.id).collect::<Vec<_>>(), vec![8]);

        // After > 30s AND once Windows stops listing 7, tombstone expires cleanly so ID 7 can be reused.
        tomb.reconcile(&[8], false, t0 + TOMBSTONE_HOLD + Duration::from_secs(1));
        assert!(!tomb.is_suppressed(&note(7, "Maya", "New message", 1_700_000_500)));
    }

    #[test]
    fn clear_all_survives_lagging_windows_polls_and_transient_empty_reads() {
        let t0 = Instant::now();
        let mut tomb = Tombstones::default();
        let list = vec![
            note(1, "Maya", "One", 100),
            note(2, "Alex", "Two", 101),
            note(3, "Sam", "Three", 102),
        ];
        tomb.clear_all(&list, &[1, 2, 3], t0);

        // Windows keeps handing 1, 2, 3 back right after Clear -> all remain hidden!
        tomb.reconcile(&[3, 2, 1], true, t0 + Duration::from_millis(500));
        let mut polled = list.clone();
        tomb.filter(&mut polled);
        assert!(polled.is_empty());

        // Transient empty poll followed by stale reappearance of 1 & 3 -> still hidden!
        tomb.reconcile(&[], false, t0 + Duration::from_secs(2));
        let mut stragglers = vec![list[0].clone(), list[2].clone(), note(4, "Jordan", "Brand new", 105)];
        tomb.filter(&mut stragglers);
        assert_eq!(stragglers.iter().map(|n| n.id).collect::<Vec<_>>(), vec![4]);

        // Even past 30s, if Windows STILL reports id 1, it stays suppressed until Windows drops it!
        tomb.reconcile(&[1, 4], false, t0 + TOMBSTONE_HOLD + Duration::from_secs(10));
        let mut still_there = vec![list[0].clone(), note(4, "Jordan", "Brand new", 105)];
        tomb.filter(&mut still_there);
        assert_eq!(still_there.iter().map(|n| n.id).collect::<Vec<_>>(), vec![4]);

        // Once Windows finally drops id 1 past 30s, tombstone clears cleanly.
        tomb.reconcile(&[4], false, t0 + TOMBSTONE_HOLD + Duration::from_secs(12));
        assert!(tomb.ids.is_empty());
    }

    #[test]
    fn sender_matching_and_deep_links_work_after_reply_removal() {
        assert!(text_matches_sender("FIMEÑOS y Estaban · 12:30", "FIMENOS y Estaban"));
        assert!(text_matches_sender("Message @Maya", "Maya"));
        assert!(!text_matches_sender("Message @Alex", "Maya"));
        assert!(is_messaging_app("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", "WhatsApp"));
        assert!(is_messaging_app("yapfast", "Yapfast"));
        assert!(!is_messaging_app("Microsoft.Windows.Shell", "Windows Security"));
        assert_eq!(
            extract_deep_link(r#"<toast launch="whatsapp://send?phone=12345"></toast>"#, "", "").as_deref(),
            Some("whatsapp://send?phone=12345")
        );
    }
}
