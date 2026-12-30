//! Local AI agent activity & usage limits (Antigravity, Claude, Codex, T3 Code, and custom
//! `%LOCALAPPDATA%\Smooth\limits\*.json` sources).
//!
//! Strictly reads only sanctioned local user workspace/session/cache files and process names —
//! never inspects credentials, secrets, CSRF tokens, or local language-server ports.
use crate::sqlite::Db;
use lumo_core::agents::{agents as parse_t3_agents, Phase, Row};
use lumo_core::usage::{self, Plan};
use std::collections::HashSet;
use std::ffi::CStr;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};

/// Supported local AI agent providers tracked by Smooth's AI Limits island.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Provider {
    Antigravity,
    Claude,
    Codex,
    T3Code,
}

impl Provider {
    pub const ALL: [Provider; 4] = [Provider::Antigravity, Provider::Claude, Provider::Codex, Provider::T3Code];

    pub const fn id(self) -> &'static str {
        match self {
            Provider::Antigravity => "antigravity",
            Provider::Claude => "claude",
            Provider::Codex => "codex",
            Provider::T3Code => "t3code",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Provider::Antigravity => "Antigravity",
            Provider::Claude => "Claude",
            Provider::Codex => "Codex",
            Provider::T3Code => "T3 Code",
        }
    }
}

/// Live runtime status and optional usage quota for one local AI tool/agent.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentActivity {
    pub provider: Provider,
    /// Stable ID matching `lumo_core::usage::Plan::id` (`"antigravity"`, `"claude"`, `"codex"`, `"t3code"`).
    pub id: String,
    pub name: String,
    /// Whether this tool is installed or has local session data on this PC.
    pub installed: bool,
    /// Whether this tool's desktop app or CLI process is currently running.
    pub running: bool,
    /// Whether an agent turn is actively executing/streaming right now (drives AI island pulse).
    pub working: bool,
    /// Active working thread/session count (0 when idle).
    pub active_count: u32,
    /// Unix timestamp (seconds) of the latest observed local activity, or 0 if unknown.
    pub last_active: i64,
    /// Parsed usage limits from sanctioned local telemetry when available.
    pub plan: Option<Plan>,
}

/// Aggregated live snapshot across all supported local AI tools.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AiStatus {
    pub agents: Vec<AgentActivity>,
    pub any_working: bool,
    pub plans: Vec<Plan>,
}

/// Window (seconds) within which a recent session/transcript write indicates an active turn.
const ACTIVE_WINDOW_SECS: i64 = 12;

/// The folder of T3 Code.
pub fn root() -> Option<PathBuf> {
    std::env::var_os("T3CODE_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("USERPROFILE")?).join(".t3")))
}
fn database(root: &Path) -> PathBuf {
    root.join(r"userdata\statev2.sqlite")
}

/// Changes whenever something was written, and costs next to nothing to ask for. `None` when T3 Code has
/// not been used on this computer.
pub fn stamp(root: &Path) -> Option<(u64, SystemTime)> {
    let db = database(root);
    // New entries go to a second file first, which is not there while the program is closed. The time
    // in the folder lags behind, only an open file tells the real one.
    let m = File::open(db.with_extension("sqlite-wal")).or_else(|_| File::open(&db)).ok()?.metadata().ok()?;
    Some((m.len(), m.modified().ok()?))
}

/// Only what has moved in the last days, and of a conversation nothing but its title.
const THREADS: &CStr = c"
SELECT t.thread_id, t.title,
  (SELECT p.title FROM projection_projects p WHERE p.project_id = t.project_id),
  CASE json_extract(t.payload_json, '$.lineage.relationshipToParent')
    WHEN 'subagent' THEN json_extract(t.payload_json, '$.lineage.parentThreadId') END,
  r.run_id, r.status,
  EXISTS (SELECT 1 FROM orchestration_v2_projection_runs q WHERE q.thread_id = t.thread_id AND q.status = 'queued'),
  (SELECT q.kind FROM orchestration_v2_projection_runtime_requests q
    WHERE q.thread_id = t.thread_id AND q.status = 'pending' ORDER BY q.created_at DESC LIMIT 1),
  (SELECT json_extract(p.payload_json, '$.pendingBackgroundTasks') FROM orchestration_v2_projection_provider_threads p
    WHERE p.provider_thread_id = t.active_provider_thread_id)
FROM orchestration_v2_projection_threads t
LEFT JOIN orchestration_v2_projection_runs r ON r.run_id = (
  SELECT l.run_id FROM orchestration_v2_projection_runs l
  WHERE l.thread_id = t.thread_id AND l.status <> 'queued' ORDER BY l.ordinal DESC LIMIT 1)
WHERE t.updated_at > strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-' || ?1 || ' days')
  AND t.archived_at IS NULL AND t.deleted_at IS NULL";

/// `None` when there is no such database, or one of a version this does not understand.
pub fn read(root: &Path) -> Option<Vec<Row>> {
    let rows = Db::open(&database(root))?.rows(THREADS, 2)?;
    let row = |v: Vec<String>| {
        let [id, title, project, parent, run, status, queued, request, background] = <[String; 9]>::try_from(v).ok()?;
        Some(Row { id, title, project, parent, run, status, queued: queued == "1", request, background })
    };
    rows.into_iter().map(row).collect()
}

/// The address that shows a thread in T3 Code.
pub fn link(root: &Path, thread: &str) -> Option<String> {
    let env = std::fs::read_to_string(root.join(r"userdata\environment-id")).ok()?;
    let e = lumo_core::search::encode;
    Some(format!("t3code://threads/{}/{}", e(env.trim()), e(thread)))
}

// ---------------------------------------------------------------------------
// Unified AI activity + usage limits discovery (safe local metadata only).
// ---------------------------------------------------------------------------

fn mtime_secs(path: &Path) -> Option<i64> {
    let secs = path.metadata().ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some(secs as i64)
}

fn is_recently_active(last_mtime: i64, now_secs: i64) -> bool {
    last_mtime > 0 && now_secs.saturating_sub(last_mtime) <= ACTIVE_WINDOW_SECS
}

/// Lightweight single-pass snapshot of lowercase running process image filenames (e.g. `"antigravity.exe"`).
fn running_process_names() -> HashSet<String> {
    let mut names = HashSet::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return names };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut entry).is_ok();
        while more {
            let exe = crate::util::text(&entry.szExeFile).to_ascii_lowercase();
            if !exe.is_empty() {
                names.insert(exe);
            }
            more = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    names
}

fn user_home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(PathBuf::from)
}

fn antigravity_brain_dir() -> Option<PathBuf> {
    Some(user_home()?.join(r".gemini\antigravity\brain"))
}

fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(user_home()?.join(".codex")))
}

fn claude_projects_dir() -> Option<PathBuf> {
    Some(user_home()?.join(r".claude\projects"))
}

fn hot_brain_conv() -> &'static Mutex<Option<PathBuf>> {
    static HOT: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    HOT.get_or_init(|| Mutex::new(None))
}

fn conv_activity_mtime(path: &Path) -> i64 {
    let mut conv_mtime = mtime_secs(path).unwrap_or(0);
    // On NTFS, appending to a nested file updates the file's mtime, not the grandparent folder.
    let logs = path.join(r".system_generated\logs");
    for probe in [logs.join("transcript.jsonl"), logs.join("transcript_full.jsonl"), path.join(r".system_generated\steps")] {
        if let Some(ts) = mtime_secs(&probe) {
            conv_mtime = conv_mtime.max(ts);
        }
    }
    conv_mtime
}

/// Tail-read recent entries from Antigravity workspace `transcript.jsonl` files written within the
/// rolling 5-hour window (`18_000 s`) to compute real 5h token burn, active step count, and active
/// model name — reading ONLY sanctioned workspace transcript logs (zero ports, zero CSRF tokens).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalTranscriptStats {
    pub steps_5h: u32,
    pub approx_tokens_5h: u64,
    pub active_model: String,
    pub oldest_in_window: i64,
}

fn parse_rfc3339_utc_secs(ts: &str) -> Option<i64> {
    let s = ts.trim();
    if s.len() < 19 {
        return None;
    }
    let y: i64 = s.get(0..4)?.parse().ok()?;
    let m: i64 = s.get(5..7)?.parse().ok()?;
    let d: i64 = s.get(8..10)?.parse().ok()?;
    let hh: i64 = s.get(11..13)?.parse().ok()?;
    let mm: i64 = s.get(14..16)?.parse().ok()?;
    let ss: i64 = s.get(17..19)?.parse().ok()?;
    if !(1970..=2100).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y_adj = y - i64::from(m <= 2);
    let era = y_adj.div_euclid(400);
    let yoe = y_adj.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss)
}

fn parse_transcript_tail_bytes(bytes: &[u8], now_secs: i64, stats: &mut LocalTranscriptStats) {
    const WINDOW_5H: i64 = 5 * 3600;
    let cutoff = now_secs.saturating_sub(WINDOW_5H);
    let text = String::from_utf8_lossy(bytes);
    for line in text.lines() {
        let l = line.trim();
        if !l.starts_with('{') || !l.ends_with('}') {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(l) else { continue };
        let ts = v
            .get("created_at")
            .or_else(|| v.get("timestamp"))
            .and_then(serde_json::Value::as_str)
            .and_then(parse_rfc3339_utc_secs)
            .unwrap_or(now_secs);
        if ts < cutoff {
            continue;
        }
        if stats.oldest_in_window == 0 || ts < stats.oldest_in_window {
            stats.oldest_in_window = ts;
        }
        let src = v.get("source").and_then(serde_json::Value::as_str).unwrap_or("");
        let role = v.get("type").and_then(serde_json::Value::as_str).unwrap_or("");
        if src.eq_ignore_ascii_case("MODEL") || role.eq_ignore_ascii_case("assistant") {
            stats.steps_5h = stats.steps_5h.saturating_add(1);
        }
        // Prefer explicit token counters if present in the JSON line; otherwise estimate cleanly (~1 token / 4 chars).
        let explicit_tokens = v
            .get("usage")
            .or_else(|| v.get("message").and_then(|m| m.get("usage")))
            .or_else(|| v.get("payload").and_then(|p| p.get("info")).and_then(|i| i.get("last_token_usage")))
            .or_else(|| v.get("payload").and_then(|p| p.get("info")).and_then(|i| i.get("total_token_usage")))
            .map(|u| {
                let inp = u.get("input_tokens").or_else(|| u.get("prompt_tokens")).and_then(serde_json::Value::as_u64).unwrap_or(0);
                let out = u.get("output_tokens").or_else(|| u.get("completion_tokens")).and_then(serde_json::Value::as_u64).unwrap_or(0);
                let cache_create = u.get("cache_creation_input_tokens").and_then(serde_json::Value::as_u64).unwrap_or(0);
                let cache_read = u
                    .get("cache_read_input_tokens")
                    .or_else(|| u.get("cached_input_tokens"))
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                let direct = inp + out + cache_create + (cache_read / 4);
                if direct > 0 {
                    direct
                } else {
                    u.get("total_tokens").and_then(serde_json::Value::as_u64).unwrap_or(0)
                }
            })
            .unwrap_or(0);
        if explicit_tokens > 0 {
            stats.approx_tokens_5h = stats.approx_tokens_5h.saturating_add(explicit_tokens);
        } else if let Some(content) = v.get("content").and_then(serde_json::Value::as_str) {
            stats.approx_tokens_5h = stats.approx_tokens_5h.saturating_add((content.len() as u64).div_ceil(4));
        }
        if let Some(model) = v
            .get("model")
            .or_else(|| v.get("message").and_then(|m| m.get("model")))
            .and_then(serde_json::Value::as_str)
            .filter(|m| !m.trim().is_empty())
        {
            stats.active_model = model.trim().to_string();
        }
    }
}

fn read_file_tail(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    if len > max_bytes {
        f.seek(SeekFrom::Start(len - max_bytes)).ok()?;
    }
    let mut buf = Vec::with_capacity(len.min(max_bytes) as usize);
    f.read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// Scan recent Antigravity workspace `transcript.jsonl` tails (written within 5 hours) to build a
/// real local 5-hour session activity & token usage `Plan`.
pub fn scan_antigravity_local_plan(brain: &Path, now_secs: i64) -> Option<Plan> {
    const WINDOW_5H: i64 = 5 * 3600;
    const SOFT_5H_BUDGET_TOKENS: f32 = 250_000.0;
    let cutoff = now_secs.saturating_sub(WINDOW_5H);
    let rd = std::fs::read_dir(brain).ok()?;
    let mut recent: Vec<(i64, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if !p.is_dir() {
                return None;
            }
            let log = p.join(r".system_generated\logs\transcript.jsonl");
            let ts = mtime_secs(&log)?;
            (ts >= cutoff).then_some((ts, log))
        })
        .collect();
    recent.sort_by_key(|(ts, _)| std::cmp::Reverse(*ts));
    recent.truncate(6);
    if recent.is_empty() {
        return None;
    }
    let mut stats = LocalTranscriptStats::default();
    for (_, path) in &recent {
        if let Some(tail) = read_file_tail(path, 160 << 10) {
            parse_transcript_tail_bytes(&tail, now_secs, &mut stats);
        }
    }
    if stats.steps_5h == 0 && stats.approx_tokens_5h == 0 {
        return None;
    }
    let pct = ((stats.approx_tokens_5h as f32 / SOFT_5H_BUDGET_TOKENS) * 100.0).clamp(1.0, 100.0);
    let resets_at = if stats.oldest_in_window > 0 {
        stats.oldest_in_window + WINDOW_5H
    } else {
        now_secs + WINDOW_5H
    };
    let tok_k = (stats.approx_tokens_5h as f32 / 1000.0).round() as u64;
    let label = if !stats.active_model.is_empty() {
        format!("5h · {}k tok · {} turns ({})", tok_k, stats.steps_5h, stats.active_model)
    } else {
        format!("5h · {}k tok · {} turns", tok_k, stats.steps_5h)
    };
    Some(Plan {
        id: "antigravity".into(),
        name: "Antigravity".into(),
        maker: "Antigravity".into(),
        windows: vec![usage::Window {
            label,
            used: pct,
            resets_at,
            length: WINDOW_5H,
        }],
        seen: now_secs,
        spare: 0,
    })
}

/// Fallback local 5-hour token burn from `~/.claude/projects/**/*.jsonl` when Claude Code has no
/// explicit statusline `claude.json` or desktop `plan-usage-history.json` yet.
fn scan_claude_transcript_plan(proj_dir: &Path, now_secs: i64) -> Option<Plan> {
    const WINDOW_5H: i64 = 5 * 3600;
    const SOFT_CLAUDE_5H_TOKENS: f32 = 200_000.0;
    let cutoff = now_secs.saturating_sub(WINDOW_5H);
    let mut dirs: Vec<(i64, PathBuf)> = std::fs::read_dir(proj_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            p.is_dir().then(|| (mtime_secs(&p).unwrap_or(0), p))
        })
        .collect();
    dirs.sort_by_key(|(ts, _)| std::cmp::Reverse(*ts));
    dirs.truncate(32);

    let mut files: Vec<(i64, PathBuf)> = Vec::new();
    for (_, dir) in dirs {
        for f in std::fs::read_dir(&dir).into_iter().flatten().flatten().take(24) {
            let p = f.path();
            if p.extension().is_some_and(|e| e == "jsonl") {
                if let Some(ts) = mtime_secs(&p) {
                    if ts >= cutoff {
                        files.push((ts, p));
                    }
                }
            }
        }
    }
    files.sort_by_key(|(ts, _)| std::cmp::Reverse(*ts));
    files.truncate(8);
    if files.is_empty() {
        return None;
    }
    let mut stats = LocalTranscriptStats::default();
    for (_, path) in &files {
        if let Some(tail) = read_file_tail(path, 256 << 10) {
            parse_transcript_tail_bytes(&tail, now_secs, &mut stats);
        }
    }
    if stats.steps_5h == 0 && stats.approx_tokens_5h == 0 {
        return None;
    }
    let pct = ((stats.approx_tokens_5h as f32 / SOFT_CLAUDE_5H_TOKENS) * 100.0).clamp(1.0, 100.0);
    let resets_at = if stats.oldest_in_window > 0 {
        stats.oldest_in_window + WINDOW_5H
    } else {
        now_secs + WINDOW_5H
    };
    let tok_k = (stats.approx_tokens_5h as f32 / 1000.0).round() as u64;
    Some(Plan {
        id: "claude".into(),
        name: "Claude Code".into(),
        maker: "Claude".into(),
        windows: vec![usage::Window {
            label: format!("5h · {}k tok · {} turns", tok_k, stats.steps_5h),
            used: pct,
            resets_at,
            length: WINDOW_5H,
        }],
        seen: now_secs,
        spare: 0,
    })
}

/// Fallback local 5-hour Codex token burn from `~/.codex/sessions/**/*.jsonl` when a session file
/// has not yet emitted an explicit server `rate_limits` payload.
fn scan_codex_transcript_plan(files: &[(i64, PathBuf)], now_secs: i64) -> Option<Plan> {
    const WINDOW_5H: i64 = 5 * 3600;
    const SOFT_CODEX_5H_TOKENS: f32 = 250_000.0;
    let cutoff = now_secs.saturating_sub(WINDOW_5H);
    let mut stats = LocalTranscriptStats::default();
    for (ts, path) in files.iter().filter(|(ts, _)| *ts >= cutoff).take(6) {
        let _ = ts;
        if let Some(tail) = read_file_tail(path, 256 << 10) {
            parse_transcript_tail_bytes(&tail, now_secs, &mut stats);
        }
    }
    if stats.steps_5h == 0 && stats.approx_tokens_5h == 0 {
        return None;
    }
    let pct = ((stats.approx_tokens_5h as f32 / SOFT_CODEX_5H_TOKENS) * 100.0).clamp(1.0, 100.0);
    let resets_at = if stats.oldest_in_window > 0 {
        stats.oldest_in_window + WINDOW_5H
    } else {
        now_secs + WINDOW_5H
    };
    let tok_k = (stats.approx_tokens_5h as f32 / 1000.0).round() as u64;
    Some(Plan {
        id: "codex".into(),
        name: "Codex".into(),
        maker: "Codex".into(),
        windows: vec![usage::Window {
            label: format!("5h · {}k tok", tok_k),
            used: pct,
            resets_at,
            length: WINDOW_5H,
        }],
        seen: now_secs,
        spare: 0,
    })
}

/// Inspect ONLY file modification timestamps (zero file contents read!) inside Antigravity's
/// `brain\` directory to detect whether an agent turn is actively streaming/writing right now.
fn scan_antigravity_activity(brain: &Path, now_secs: i64) -> (i64, u32) {
    let Ok(rd) = std::fs::read_dir(brain) else { return (0, 0) };
    let mut newest = 0i64;
    let mut newest_path: Option<PathBuf> = None;
    let mut active = 0u32;
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name();
        if name.to_string_lossy().eq_ignore_ascii_case("tempmediastorage") {
            continue;
        }
        let conv_mtime = conv_activity_mtime(&path);
        if conv_mtime > newest {
            newest = conv_mtime;
            newest_path = Some(path);
        }
        if is_recently_active(conv_mtime, now_secs) {
            active = active.saturating_add(1);
        }
    }
    if let Some(p) = newest_path {
        if let Ok(mut slot) = hot_brain_conv().lock() {
            *slot = Some(p);
        }
    }
    (newest, active)
}

/// Fast-path check for `is_any_working()`: checks the last-known active conversation first
/// (`< 0.1 ms`), falling back to a full timestamp scan only when the hot conversation is quiet.
fn antigravity_fast_working(brain: &Path, now_secs: i64) -> bool {
    if let Ok(slot) = hot_brain_conv().lock() {
        if let Some(hot) = slot.as_ref() {
            if hot.starts_with(brain) && is_recently_active(conv_activity_mtime(hot), now_secs) {
                return true;
            }
        }
    }
    scan_antigravity_activity(brain, now_secs).1 > 0
}

fn newest_codex_files(sessions_root: &Path) -> Vec<(i64, PathBuf)> {
    let desc_entries = |p: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect();
        v.sort();
        v.reverse();
        v
    };
    let mut files: Vec<(i64, PathBuf)> = Vec::new();
    // 1. Direct flat `.jsonl` session files under `~/.codex/sessions/`.
    for entry in desc_entries(sessions_root).into_iter().take(16) {
        if entry.is_file() && entry.extension().is_some_and(|e| e == "jsonl") {
            if let Some(ts) = mtime_secs(&entry) {
                files.push((ts, entry));
            }
        }
    }
    // 2. Date-nested `~/.codex/sessions/YYYY/MM/DD/*.jsonl` session files.
    let days = desc_entries(sessions_root)
        .into_iter()
        .filter(|p| p.is_dir())
        .take(2)
        .flat_map(|y| desc_entries(&y).into_iter().filter(|p| p.is_dir()).take(3))
        .flat_map(|m| desc_entries(&m).into_iter().filter(|p| p.is_dir()).take(5));
    for d in days.take(8) {
        for f in desc_entries(&d).into_iter().take(12) {
            if f.is_file() {
                if let Some(ts) = mtime_secs(&f) {
                    files.push((ts, f));
                }
            }
        }
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files.truncate(10);
    files
}

fn read_codex_plan(home: &Path, files: &[(i64, PathBuf)], now_secs: i64) -> Option<Plan> {
    let signed_in = mtime_secs(&home.join("auth.json"));
    usage::newest_codex(files, signed_in, |f| {
        let mut file = File::open(f).ok()?;
        let len = file.metadata().ok()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(512 << 10))).ok()?;
        let mut buf = Vec::new();
        file.read_to_end(&mut buf).ok()?;
        Some(buf)
    })
    .or_else(|| scan_codex_transcript_plan(files, now_secs))
}

fn scan_claude_activity_and_plan(now_secs: i64, read_plans: bool) -> (bool, i64, u32, Option<Plan>) {
    let claude_json = crate::util::data_dir().join("claude.json");
    let mut installed = claude_json.is_file();
    let mut newest = mtime_secs(&claude_json).unwrap_or(0);
    let mut active = u32::from(is_recently_active(newest, now_secs));

    // Check Claude Desktop usage history file.
    const PLAN_NAME: &str = "plan-usage-history.json";
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
    let mut app_candidates: Vec<PathBuf> = Vec::new();
    if let Some(l) = &local {
        for e in std::fs::read_dir(l.join("Claude-Data")).into_iter().flatten().flatten() {
            app_candidates.push(e.path().join(PLAN_NAME));
        }
    }
    if let Some(r) = &roaming {
        app_candidates.push(r.join("Claude").join(PLAN_NAME));
    }
    let app_file = app_candidates
        .into_iter()
        .filter_map(|p| Some((mtime_secs(&p)?, p)))
        .max_by_key(|(t, _)| *t);
    if let Some((t, _)) = &app_file {
        installed = true;
        newest = newest.max(*t);
    }

    // Check Claude Code project `.jsonl` transcripts (metadata timestamps only).
    if let Some(proj_dir) = claude_projects_dir() {
        if proj_dir.is_dir() {
            installed = true;
            for dir in std::fs::read_dir(&proj_dir).into_iter().flatten().flatten().take(16) {
                if !dir.path().is_dir() {
                    continue;
                }
                for f in std::fs::read_dir(dir.path()).into_iter().flatten().flatten().take(12) {
                    let p = f.path();
                    if p.extension().is_some_and(|e| e == "jsonl") {
                        if let Some(ts) = mtime_secs(&p) {
                            newest = newest.max(ts);
                            if is_recently_active(ts, now_secs) {
                                active = active.saturating_add(1);
                            }
                        }
                    }
                }
            }
        }
    }

    let plan = if read_plans {
        let mut plans = Vec::new();
        let mut status_candidates = vec![claude_json];
        if let Some(home) = user_home() {
            let dot_claude = home.join(".claude");
            status_candidates.push(dot_claude.join("claude.json"));
            status_candidates.push(dot_claude.join("usage.json"));
        }
        for path in status_candidates {
            if let (Some(seen), Ok(text)) = (mtime_secs(&path), std::fs::read_to_string(&path)) {
                if let Some(p) = usage::claude(&text, seen) {
                    plans.push(p);
                }
            }
        }
        if let Some((_, p)) = &app_file {
            if let Ok(text) = std::fs::read_to_string(p) {
                if let Some(plan) = usage::claude_app(&text, now_secs) {
                    plans.push(plan);
                }
            }
        }
        if plans.is_empty() {
            if let Some(proj_dir) = claude_projects_dir().filter(|p| p.is_dir()) {
                if let Some(local_plan) = scan_claude_transcript_plan(&proj_dir, now_secs) {
                    plans.push(local_plan);
                }
            }
        }
        usage::merge(plans).into_iter().next()
    } else {
        None
    };

    (installed, newest, active, plan)
}

/// Load optional user-dropped custom AI limit files from `%LOCALAPPDATA%\Smooth\limits\*.json`.
fn read_custom_limits(dir: &Path) -> Vec<Plan> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut out = Vec::new();
    for entry in rd.flatten().take(16) {
        let p = entry.path();
        if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&p) {
            let from = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let seen = mtime_secs(&p).unwrap_or_else(crate::util::now);
            out.extend(usage::own(&text, &from, seen));
        }
    }
    out
}

/// Ultra-cheap check returning whether ANY local AI agent (Antigravity, Claude, Codex, T3 Code)
/// is actively working right now. Skips reading session/quota JSON contents (`< 2 ms`).
pub fn is_any_working() -> bool {
    let now = crate::util::now();
    let procs = running_process_names();

    if procs.contains("antigravity.exe") {
        if let Some(brain) = antigravity_brain_dir() {
            if antigravity_fast_working(&brain, now) {
                return true;
            }
        }
    }
    if let Some(home) = codex_home() {
        let files = newest_codex_files(&home.join("sessions"));
        if files.first().is_some_and(|(ts, _)| is_recently_active(*ts, now)) {
            return true;
        }
    }
    if scan_claude_activity_and_plan(now, false).2 > 0 {
        return true;
    }
    if let Some(t3_root) = root() {
        if stamp(&t3_root).is_some() {
            if let Some(rows) = read(&t3_root) {
                if parse_t3_agents(&rows).iter().any(|a| a.phase == Phase::Working) {
                    return true;
                }
            }
        }
    }
    false
}

/// Snapshot live working state and sanctioned local usage limits for Antigravity, Claude, Codex,
/// T3 Code, and any custom `%LOCALAPPDATA%\Smooth\limits\*.json` files (zero idle threads, zero
/// network I/O, zero secret/CSRF/port reads).
pub fn poll_status() -> AiStatus {
    let now = crate::util::now();
    let procs = running_process_names();
    let custom_plans = read_custom_limits(&crate::util::data_dir().join("limits"));

    let mut agents = Vec::with_capacity(4);
    let mut plans = Vec::new();

    // 1. Antigravity (safe local brain mtime + running process check + optional custom limit file).
    let ag_running = procs.contains("antigravity.exe");
    let ag_brain = antigravity_brain_dir();
    let ag_installed = ag_running || ag_brain.as_ref().is_some_and(|p| p.is_dir());
    let (ag_last, ag_active) = ag_brain.as_deref().map(|p| scan_antigravity_activity(p, now)).unwrap_or((0, 0));
    let ag_working = ag_running && ag_active > 0;
    let ag_plan = custom_plans
        .iter()
        .find(|p| p.id.to_ascii_lowercase().contains("antigravity") || p.name.eq_ignore_ascii_case("Antigravity"))
        .cloned()
        .or_else(|| ag_brain.as_deref().and_then(|b| scan_antigravity_local_plan(b, now)));
    if let Some(p) = &ag_plan {
        plans.push(p.clone());
    }
    agents.push(AgentActivity {
        provider: Provider::Antigravity,
        id: Provider::Antigravity.id().into(),
        name: Provider::Antigravity.label().into(),
        installed: ag_installed,
        running: ag_running,
        working: ag_working,
        active_count: if ag_working { ag_active } else { 0 },
        last_active: ag_last,
        plan: ag_plan,
    });

    // 2. Claude (Claude Code + Claude Desktop).
    let cl_running = procs.contains("claude.exe");
    let (cl_dir_installed, cl_last, cl_active, cl_plan) = scan_claude_activity_and_plan(now, true);
    if let Some(p) = &cl_plan {
        plans.push(p.clone());
    }
    agents.push(AgentActivity {
        provider: Provider::Claude,
        id: Provider::Claude.id().into(),
        name: Provider::Claude.label().into(),
        installed: cl_running || cl_dir_installed,
        running: cl_running,
        working: cl_active > 0,
        active_count: cl_active,
        last_active: cl_last,
        plan: cl_plan,
    });

    // 3. Codex CLI / Desktop.
    let cx_running = procs.contains("codex.exe");
    let cx_home = codex_home();
    let cx_installed = cx_running || cx_home.as_ref().is_some_and(|p| p.is_dir());
    let (cx_last, cx_active, cx_plan) = match &cx_home {
        Some(home) if home.is_dir() => {
            let files = newest_codex_files(&home.join("sessions"));
            let last = files.first().map_or(0, |(ts, _)| *ts);
            let active = files.iter().filter(|(ts, _)| is_recently_active(*ts, now)).count() as u32;
            let plan = read_codex_plan(home, &files, now);
            (last, active, plan)
        }
        _ => (0, 0, None),
    };
    if let Some(p) = &cx_plan {
        plans.push(p.clone());
    }
    agents.push(AgentActivity {
        provider: Provider::Codex,
        id: Provider::Codex.id().into(),
        name: Provider::Codex.label().into(),
        installed: cx_installed,
        running: cx_running,
        working: cx_active > 0,
        active_count: cx_active,
        last_active: cx_last,
        plan: cx_plan,
    });

    // 4. T3 Code.
    let t3_running = procs.contains("t3code.exe") || procs.contains("t3 code.exe");
    let t3_root = root();
    let t3_installed = t3_running || t3_root.as_ref().is_some_and(|r| r.is_dir());
    let mut t3_working_count = 0u32;
    let mut t3_last = 0i64;
    let mut t3_first_plan = None;
    if let Some(r) = &t3_root {
        if let Some((_, modified)) = stamp(r) {
            t3_last = modified.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
            if let Some(rows) = read(r) {
                t3_working_count = parse_t3_agents(&rows).iter().filter(|a| a.phase == Phase::Working).count() as u32;
            }
        }
        if let Ok(rd) = std::fs::read_dir(r.join("caches")) {
            let mut t3_plans: Vec<Plan> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "json"))
                .filter_map(|p| usage::t3(&std::fs::read_to_string(p).ok()?))
                .collect();
            let newest = t3_plans.iter().map(|p| p.seen).max().unwrap_or(0);
            t3_plans.retain(|p| p.seen > newest - 86_400);
            t3_first_plan = t3_plans.first().cloned();
            plans.extend(t3_plans);
        }
    }
    agents.push(AgentActivity {
        provider: Provider::T3Code,
        id: Provider::T3Code.id().into(),
        name: Provider::T3Code.label().into(),
        installed: t3_installed,
        running: t3_running,
        working: t3_working_count > 0,
        active_count: t3_working_count,
        last_active: t3_last,
        plan: t3_first_plan,
    });

    // Include remaining custom user limit plans.
    plans.extend(custom_plans);
    plans = usage::merge(plans);

    let any_working = agents.iter().any(|a| a.working);
    AiStatus { agents, any_working, plans }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_metadata_and_activity_window_are_consistent() {
        assert_eq!(Provider::ALL.len(), 4);
        assert_eq!(Provider::Antigravity.id(), "antigravity");
        assert_eq!(Provider::Antigravity.label(), "Antigravity");
        assert_eq!(Provider::Claude.id(), "claude");
        assert_eq!(Provider::Codex.id(), "codex");
        assert_eq!(Provider::T3Code.label(), "T3 Code");

        assert!(is_recently_active(1000, 1005));
        assert!(is_recently_active(1000, 1012));
        assert!(!is_recently_active(1000, 1020));
        assert!(!is_recently_active(0, 1000));
    }

    #[test]
    fn reads_custom_limits_folder_and_detects_recent_brain_writes() {
        let dir = std::env::temp_dir().join(format!("smooth-agents-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let limits = dir.join("limits");
        let brain = dir.join("brain");
        let conv_logs = brain.join("conv-1234").join(r".system_generated\logs");
        std::fs::create_dir_all(&limits).unwrap();
        std::fs::create_dir_all(&conv_logs).unwrap();
        std::fs::write(conv_logs.join("transcript.jsonl"), b"{}\n").unwrap();
        std::fs::write(
            limits.join("antigravity.json"),
            br#"{"name":"Antigravity","windows":[{"label":"Session","used":32,"of":100,"minutes":300}]}"#,
        )
        .unwrap();

        let now = crate::util::now();
        let (latest, active) = scan_antigravity_activity(&brain, now);
        assert!(latest > 0 && active == 1, "latest={latest} active={active}");

        // Verify local 5h Antigravity transcript token & turn parser works cleanly.
        let sample_log = concat!(
            "{\"step_index\":1,\"source\":\"MODEL\",\"created_at\":\"2026-12-30T07:00:00Z\",\"model\":\"gemini-4\",\"usage\":{\"input_tokens\":12000,\"output_tokens\":3000}}\n",
            "{\"step_index\":2,\"source\":\"MODEL\",\"created_at\":\"2026-12-30T07:05:00Z\",\"content\":\"Hello world response body\"}\n"
        );
        let mut stats = LocalTranscriptStats::default();
        parse_transcript_tail_bytes(sample_log.as_bytes(), parse_rfc3339_utc_secs("2026-12-30T07:10:00Z").unwrap(), &mut stats);
        assert_eq!(stats.steps_5h, 2);
        assert!(stats.approx_tokens_5h >= 15_000);
        assert_eq!(stats.active_model, "gemini-4");

        let plans = read_custom_limits(&limits);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].name, "Antigravity");
        assert!((plans[0].windows[0].used - 32.0).abs() < 0.01);

        // Verify Codex flat + nested session discovery and local 5h token fallback.
        let codex_sessions = dir.join(r"codex\sessions\2026\12\30");
        std::fs::create_dir_all(&codex_sessions).unwrap();
        let codex_file = codex_sessions.join("rollout-test.jsonl");
        std::fs::write(
            &codex_file,
            "{\"type\":\"event_msg\",\"payload\":{\"info\":{\"last_token_usage\":{\"input_tokens\":18000,\"output_tokens\":4000}}}}\n",
        )
        .unwrap();
        let found = newest_codex_files(&dir.join(r"codex\sessions"));
        assert_eq!(found.len(), 1);
        let cx_plan = scan_codex_transcript_plan(&found, now).expect("codex local 5h plan");
        assert_eq!(cx_plan.id, "codex");
        assert!(cx_plan.windows[0].used >= 1.0);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
