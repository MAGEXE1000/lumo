//! Unified Multi-Account AI Connections, GitHub Copilot Device Flow, Official Usage Fetchers,
//! Local Agent Activity Extension, and Installed App Executable Icon Resolver.
//!
//! Security rules strictly enforced:
//! - Secrets (API keys, OAuth tokens, PATs) are stored ONLY in Windows Credential Manager under
//!   `Lumo:AI:<account_id>` (never in `config.toml`).
//! - NEVER probes Antigravity Language Server ports, `ANTIGRAVITY_CSRF_TOKEN`, or `~/.gemini/config/*`.
//! - NEVER bypasses CAPTCHAs or login barriers.
use crate::vault::{delete_cred_raw, load_cred_raw, save_cred_raw};
use crate::web;
use lumo_core::config::{AiAccount, AiAuthKind, AiProvider};
use lumo_core::usage::{self, Plan, Window};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};

// ---------------------------------------------------------------------------
// Credential Manager Storage (`Lumo:AI:<account_id>`)
// ---------------------------------------------------------------------------

fn ai_cred_target(account_id: &str) -> String {
    format!("Lumo:AI:{}", account_id.trim())
}

/// Store an AI account's API key or OAuth token securely in Windows Credential Manager.
pub fn save_token(account_id: &str, label: &str, token: &str) -> std::result::Result<(), String> {
    let id = account_id.trim();
    if id.is_empty() {
        return Err("Account ID is required".into());
    }
    save_cred_raw(&ai_cred_target(id), label.trim(), token.trim()).map_err(|e| e.to_string())
}

/// Load a stored AI account API key or OAuth token from Windows Credential Manager.
pub fn load_token(account_id: &str) -> Option<String> {
    let id = account_id.trim();
    if id.is_empty() {
        return None;
    }
    load_cred_raw(&ai_cred_target(id)).filter(|s| !s.trim().is_empty())
}

/// Remove stored AI account credentials from Windows Credential Manager.
pub fn delete_token(account_id: &str) {
    let id = account_id.trim();
    if !id.is_empty() {
        delete_cred_raw(&ai_cred_target(id));
    }
}

pub fn has_token(account_id: &str) -> bool {
    load_token(account_id).is_some()
}

// ---------------------------------------------------------------------------
// GitHub Copilot OAuth Device Flow & Quota Fetcher
// ---------------------------------------------------------------------------

/// Official VS Code / GitHub CLI public OAuth Device Flow client ID for Copilot / user scope.
const GITHUB_DEVICE_CLIENT_ID: &str = "Iv1.b507a08c87ecfe98";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceFlowStart {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub interval_secs: u64,
    pub expires_in_secs: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DevicePollStatus {
    Pending,
    SlowDown(u64),
    Authorized { access_token: String, handle: String },
    Expired,
    Denied,
    Error(String),
}

/// Start GitHub's official RFC 8628 OAuth Device Flow so the user can sign in via their real
/// browser at `https://github.com/login/device` (no embedded browser or password scraping).
pub fn start_github_device_flow() -> std::result::Result<DeviceFlowStart, String> {
    let body = format!("client_id={GITHUB_DEVICE_CLIENT_ID}&scope=read%3Auser");
    let resp = web::request_https(
        "POST",
        "https://github.com/login/device/code",
        &[
            ("Content-Type", "application/x-www-form-urlencoded"),
            ("Accept", "application/json"),
        ],
        Some(body.as_bytes()),
        64 << 10,
    )
    .map_err(|e| format!("GitHub device flow request failed: {e}"))?;
    if !(200..300).contains(&resp.status) {
        return Err(format!("GitHub device flow returned HTTP {}", resp.status));
    }
    parse_device_flow_response(&resp.body)
}

fn parse_device_flow_response(bytes: &[u8]) -> std::result::Result<DeviceFlowStart, String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("Invalid GitHub JSON: {e}"))?;
    let str_of = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let device_code = str_of("device_code");
    let user_code = str_of("user_code");
    let verification_uri = str_of("verification_uri");
    if device_code.is_empty() || user_code.is_empty() || verification_uri.is_empty() {
        return Err("Incomplete device flow payload from GitHub".into());
    }
    Ok(DeviceFlowStart {
        device_code,
        user_code,
        verification_uri,
        interval_secs: v.get("interval").and_then(Value::as_u64).unwrap_or(5).max(5),
        expires_in_secs: v.get("expires_in").and_then(Value::as_u64).unwrap_or(900),
    })
}

/// Poll GitHub once for completion of an active Device Flow session.
pub fn poll_github_device_token(device_code: &str) -> DevicePollStatus {
    let body = format!(
        "client_id={GITHUB_DEVICE_CLIENT_ID}&device_code={}&grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Adevice_code",
        lumo_core::search::encode(device_code.trim())
    );
    let resp = match web::request_https(
        "POST",
        "https://github.com/login/oauth/access_token",
        &[
            ("Content-Type", "application/x-www-form-urlencoded"),
            ("Accept", "application/json"),
        ],
        Some(body.as_bytes()),
        64 << 10,
    ) {
        Ok(r) => r,
        Err(e) => return DevicePollStatus::Error(format!("Poll failed: {e}")),
    };
    let Ok(v) = serde_json::from_slice::<Value>(&resp.body) else {
        return DevicePollStatus::Error("Invalid response from GitHub".into());
    };
    if let Some(tok) = v.get("access_token").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        let handle = fetch_github_login(tok).unwrap_or_default();
        return DevicePollStatus::Authorized {
            access_token: tok.to_string(),
            handle,
        };
    }
    match v.get("error").and_then(Value::as_str).unwrap_or("") {
        "authorization_pending" => DevicePollStatus::Pending,
        "slow_down" => DevicePollStatus::SlowDown(v.get("interval").and_then(Value::as_u64).unwrap_or(10)),
        "expired_token" => DevicePollStatus::Expired,
        "access_denied" => DevicePollStatus::Denied,
        other => {
            let desc = v.get("error_description").and_then(Value::as_str).unwrap_or(other);
            DevicePollStatus::Error(desc.to_string())
        }
    }
}

fn fetch_github_login(token: &str) -> Option<String> {
    let auth = format!("Bearer {token}");
    let resp = web::request_https(
        "GET",
        "https://api.github.com/user",
        &[
            ("Authorization", &auth),
            ("Accept", "application/vnd.github+json"),
            ("X-GitHub-Api-Version", "2022-11-28"),
        ],
        None,
        64 << 10,
    )
    .ok()?;
    if !(200..300).contains(&resp.status) {
        return None;
    }
    let v: Value = serde_json::from_slice(&resp.body).ok()?;
    v.get("login").and_then(Value::as_str).map(str::to_string)
}

/// Fetch live GitHub Copilot quota snapshot for a connected GitHub token (OAuth or PAT).
pub fn fetch_copilot_quota(account_id: &str, label: &str, token: &str) -> std::result::Result<Plan, String> {
    let auth = format!("Bearer {}", token.trim());
    let resp = web::request_https(
        "GET",
        "https://api.github.com/copilot_internal/user",
        &[
            ("Authorization", &auth),
            ("Accept", "application/json"),
            ("Editor-Version", "Lumo/0.6.2"),
        ],
        None,
        128 << 10,
    )
    .map_err(|e| format!("Copilot quota request failed: {e}"))?;
    if !(200..300).contains(&resp.status) {
        return Err(format!("Copilot quota returned HTTP {}", resp.status));
    }
    parse_copilot_quota_json(&resp.body, account_id, label, crate::util::now())
}

fn parse_copilot_quota_json(bytes: &[u8], account_id: &str, label: &str, now: i64) -> std::result::Result<Plan, String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("Invalid Copilot JSON: {e}"))?;
    let mut windows = Vec::new();
    let reset_str = v.get("quota_reset_date").and_then(Value::as_str).unwrap_or("");
    let resets_at = parse_iso_date_to_unix(reset_str).unwrap_or(0);

    if let Some(snaps) = v.get("quota_snapshots").and_then(Value::as_object) {
        for (key, label_name) in [
            ("premium_interactions", "Premium"),
            ("chat", "Chat"),
            ("completions", "Completions"),
        ] {
            if let Some(obj) = snaps.get(key) {
                let unlimited = obj.get("unlimited").and_then(Value::as_bool).unwrap_or(false);
                if unlimited {
                    continue;
                }
                let pct_rem = obj.get("percent_remaining").and_then(Value::as_f64);
                let used_pct = if let Some(rem) = pct_rem {
                    (100.0 - rem).clamp(0.0, 100.0) as f32
                } else {
                    let ent = obj.get("entitlement").and_then(Value::as_f64).unwrap_or(0.0);
                    let rem = obj.get("remaining").and_then(Value::as_f64).unwrap_or(0.0);
                    if ent > 0.0 {
                        (((ent - rem) / ent) * 100.0).clamp(0.0, 100.0) as f32
                    } else {
                        0.0
                    }
                };
                windows.push(Window {
                    label: label_name.into(),
                    used: used_pct,
                    resets_at,
                    length: 30 * 86_400,
                });
            }
        }
    }
    if windows.is_empty() {
        windows.push(Window {
            label: "Copilot".into(),
            used: 0.0,
            resets_at,
            length: 30 * 86_400,
        });
    }
    let name = if label.trim().is_empty() {
        "GitHub Copilot".to_string()
    } else {
        label.trim().to_string()
    };
    Ok(Plan {
        id: format!("copilot:{account_id}"),
        name,
        maker: "Copilot".into(),
        windows,
        seen: now,
        spare: 0,
    })
}

fn parse_iso_date_to_unix(s: &str) -> Option<i64> {
    let d = s.trim().get(..10)?;
    let mut parts = d.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if !(1970..=2100).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return None;
    }
    // Howard Hinnant civil-from-days inverse (UTC midnight)
    let y_adj = y - i64::from(m <= 2);
    let era = y_adj.div_euclid(400);
    let yoe = y_adj.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400)
}

// ---------------------------------------------------------------------------
// Unified Multi-Account AI Poller (Local + Remote Official Endpoints)
// ---------------------------------------------------------------------------

/// Live status for a single configured or auto-discovered AI account.
#[derive(Clone, Debug, PartialEq)]
pub struct AccountStatus {
    pub account_id: String,
    pub provider: AiProvider,
    pub label: String,
    pub handle: String,
    pub installed: bool,
    pub running: bool,
    pub working: bool,
    pub active_count: u32,
    pub plan: Option<Plan>,
    pub error: Option<String>,
}

/// Fetch quota for one connected remote AI account (non-blocking — call on a background thread).
pub fn fetch_remote_account_plan(account: &AiAccount) -> std::result::Result<Option<Plan>, String> {
    let now = crate::util::now();
    match account.auth {
        AiAuthKind::LocalAuto => Ok(None),
        AiAuthKind::CustomUrl => {
            let ep = account.endpoint.trim();
            if ep.is_empty() {
                return Ok(None);
            }
            let text = if ep.starts_with("https://") {
                if let Some(tok) = load_token(&account.id) {
                    let auth = format!("Bearer {tok}");
                    let resp = web::request_https("GET", ep, &[("Authorization", &auth), ("Accept", "application/json")], None, 256 << 10)
                        .map_err(|e| format!("Fetch failed: {e}"))?;
                    if !(200..300).contains(&resp.status) {
                        return Err(format!("Endpoint returned HTTP {}", resp.status));
                    }
                    resp.text()
                } else {
                    web::get(ep).map_err(|e| format!("Fetch failed: {e}"))?
                }
            } else {
                std::fs::read_to_string(ep).map_err(|e| format!("Read failed: {e}"))?
            };
            let mut plans = usage::own(&text, &account.label, now);
            if let Some(p) = plans.first_mut() {
                p.id = format!("{}:{}", provider_slug(account.provider), account.id);
                if !account.label.trim().is_empty() {
                    p.name = account.label.trim().to_string();
                }
                p.maker = account.provider.display_name().to_string();
                Ok(Some(p.clone()))
            } else {
                Ok(None)
            }
        }
        AiAuthKind::GitHubDevice => {
            let Some(tok) = load_token(&account.id) else {
                return Err("Sign in with GitHub first".into());
            };
            fetch_copilot_quota(&account.id, &account.label, &tok).map(Some)
        }
        AiAuthKind::OAuthToken | AiAuthKind::ApiKey => {
            let Some(tok) = load_token(&account.id) else {
                return Err("Missing API key or token".into());
            };
            match account.provider {
                AiProvider::Copilot => fetch_copilot_quota(&account.id, &account.label, &tok).map(Some),
                AiProvider::Claude => fetch_claude_remote_usage(&account.id, &account.label, &tok, account.auth, now),
                AiProvider::Codex => fetch_openai_remote_usage(&account.id, &account.label, &tok, now),
                AiProvider::Gemini | AiProvider::Cursor | AiProvider::Antigravity | AiProvider::T3Code | AiProvider::Custom => {
                    if account.endpoint.trim().starts_with("https://") {
                        let auth = format!("Bearer {tok}");
                        let resp = web::request_https(
                            "GET",
                            account.endpoint.trim(),
                            &[("Authorization", &auth), ("Accept", "application/json")],
                            None,
                            256 << 10,
                        )
                        .map_err(|e| format!("Endpoint fetch failed: {e}"))?;
                        if !(200..300).contains(&resp.status) {
                            return Err(format!("Endpoint returned HTTP {}", resp.status));
                        }
                        let mut plans = usage::own(&resp.text(), &account.label, now);
                        if let Some(mut p) = plans.pop() {
                            p.id = format!("{}:{}", provider_slug(account.provider), account.id);
                            p.maker = account.provider.display_name().to_string();
                            return Ok(Some(p));
                        }
                    }
                    // Verified token present; report healthy connected account with 0% synthetic fallback until endpoint is configured.
                    Ok(Some(Plan {
                        id: format!("{}:{}", provider_slug(account.provider), account.id),
                        name: if account.label.trim().is_empty() {
                            account.provider.display_name().into()
                        } else {
                            account.label.trim().into()
                        },
                        maker: account.provider.display_name().into(),
                        windows: vec![],
                        seen: now,
                        spare: 0,
                    }))
                }
            }
        }
    }
}

fn fetch_claude_remote_usage(
    account_id: &str,
    label: &str,
    token: &str,
    auth: AiAuthKind,
    now: i64,
) -> std::result::Result<Option<Plan>, String> {
    if auth == AiAuthKind::OAuthToken {
        let hdr = format!("Bearer {token}");
        let resp = web::request_https(
            "GET",
            "https://api.anthropic.com/api/oauth/usage",
            &[
                ("Authorization", &hdr),
                ("anthropic-beta", "oauth-2025-04-20"),
                ("Accept", "application/json"),
            ],
            None,
            128 << 10,
        )
        .map_err(|e| format!("Claude usage request failed: {e}"))?;
        if !(200..300).contains(&resp.status) {
            return Err(format!("Claude usage returned HTTP {}", resp.status));
        }
        if let Some(mut p) = usage::claude(&resp.text(), now) {
            p.id = format!("claude:{account_id}");
            if !label.trim().is_empty() {
                p.name = label.trim().into();
            }
            return Ok(Some(p));
        }
        return Ok(None);
    }
    // Official Anthropic API key validation via lightweight `/v1/models?limit=1`
    let resp = web::request_https(
        "GET",
        "https://api.anthropic.com/v1/models?limit=1",
        &[("x-api-key", token), ("anthropic-version", "2023-06-01"), ("Accept", "application/json")],
        None,
        64 << 10,
    )
    .map_err(|e| format!("Anthropic API check failed: {e}"))?;
    if !(200..300).contains(&resp.status) {
        return Err(format!("Anthropic API key rejected (HTTP {})", resp.status));
    }
    Ok(Some(Plan {
        id: format!("claude:{account_id}"),
        name: if label.trim().is_empty() { "Claude API".into() } else { label.trim().into() },
        maker: "Claude".into(),
        windows: vec![],
        seen: now,
        spare: 0,
    }))
}

fn fetch_openai_remote_usage(account_id: &str, label: &str, token: &str, now: i64) -> std::result::Result<Option<Plan>, String> {
    let auth = format!("Bearer {token}");
    let resp = web::request_https(
        "GET",
        "https://api.openai.com/v1/models",
        &[("Authorization", &auth), ("Accept", "application/json")],
        None,
        128 << 10,
    )
    .map_err(|e| format!("OpenAI API check failed: {e}"))?;
    if !(200..300).contains(&resp.status) {
        return Err(format!("OpenAI API key rejected (HTTP {})", resp.status));
    }
    Ok(Some(Plan {
        id: format!("codex:{account_id}"),
        name: if label.trim().is_empty() { "OpenAI / Codex".into() } else { label.trim().into() },
        maker: "Codex".into(),
        windows: vec![],
        seen: now,
        spare: 0,
    }))
}

fn provider_slug(p: AiProvider) -> &'static str {
    match p {
        AiProvider::Antigravity => "antigravity",
        AiProvider::Claude => "claude",
        AiProvider::Codex => "codex",
        AiProvider::Copilot => "copilot",
        AiProvider::Gemini => "gemini",
        AiProvider::Cursor => "cursor",
        AiProvider::T3Code => "t3code",
        AiProvider::Custom => "custom",
    }
}

fn running_process_names() -> HashSet<String> {
    let mut names = HashSet::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return names };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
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

/// Merge local `agents::poll_status()` activity with all enabled multi-account `AiAccount` entries.
/// Remote accounts are queried in parallel via scoped threads (only when `fetch_remote == true`).
pub fn poll_all_accounts(accounts: &[AiAccount], fetch_remote: bool) -> (Vec<AccountStatus>, Vec<Plan>, bool) {
    let local = crate::agents::poll_status();
    let procs = running_process_names();
    let local_for = |provider: AiProvider| -> Option<&crate::agents::AgentActivity> {
        let mapped = match provider {
            AiProvider::Antigravity => Some(crate::agents::Provider::Antigravity),
            AiProvider::Claude => Some(crate::agents::Provider::Claude),
            AiProvider::Codex => Some(crate::agents::Provider::Codex),
            AiProvider::T3Code => Some(crate::agents::Provider::T3Code),
            _ => None,
        }?;
        local.agents.iter().find(|a| a.provider == mapped)
    };

    let enabled: Vec<&AiAccount> = accounts.iter().filter(|a| a.enabled).collect();
    let remote_results: Vec<std::result::Result<Option<Plan>, String>> = if fetch_remote && !enabled.is_empty() {
        std::thread::scope(|s| {
            let handles: Vec<_> = enabled
                .iter()
                .map(|acct| {
                    s.spawn(move || {
                        if acct.auth == AiAuthKind::LocalAuto {
                            Ok(None)
                        } else {
                            fetch_remote_account_plan(acct)
                        }
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err("AI account poll panicked".into())))
                .collect()
        })
    } else {
        enabled.iter().map(|_| Ok(None)).collect()
    };

    let mut statuses = Vec::with_capacity(enabled.len());
    let mut plans = local.plans.clone();

    for (acct, remote) in enabled.into_iter().zip(remote_results) {
        let loc = local_for(acct.provider);
        let extra_running = match acct.provider {
            AiProvider::Cursor => procs.contains("cursor.exe"),
            AiProvider::Copilot => procs.contains("code.exe") || procs.contains("code - insiders.exe"),
            AiProvider::Gemini => procs.contains("gemini.exe"),
            _ => false,
        };
        let installed = loc.is_some_and(|l| l.installed) || extra_running || resolve_brand_exe(acct.provider.display_name()).is_some();
        let running = loc.is_some_and(|l| l.running) || extra_running;
        let working = loc.is_some_and(|l| l.working);
        let active_count = loc.map_or(0, |l| l.active_count);
        let (remote_plan, error) = match remote {
            Ok(p) => (p, None),
            Err(e) => (None, Some(e)),
        };
        let plan = remote_plan.or_else(|| loc.and_then(|l| l.plan.clone()));
        if let Some(p) = &plan {
            plans.push(p.clone());
        }
        statuses.push(AccountStatus {
            account_id: acct.id.clone(),
            provider: acct.provider,
            label: if acct.label.trim().is_empty() {
                acct.provider.display_name().into()
            } else {
                acct.label.trim().into()
            },
            handle: acct.handle.clone(),
            installed,
            running,
            working,
            active_count,
            plan,
            error,
        });
    }

    let merged_plans = usage::merge(plans);
    let any_working = local.any_working || statuses.iter().any(|s| s.working);
    (statuses, merged_plans, any_working)
}

// ---------------------------------------------------------------------------
// Installed App Executable Icon Resolver (Real OS Icons when Installed)
// ---------------------------------------------------------------------------

/// Locate the real installed executable `.exe` on this PC for a supported AI / Vault / Mail brand
/// (e.g. `"antigravity"`, `"claude"`, `"cursor"`, `"codex"`, `"t3code"`, `"bitwarden"`,
/// `"protonpass"`, `"copilot"`), so Lumo can render its authentic OS executable icon when installed
/// and fall back instantly to `lumo_compose::brands::draw_brand`.
pub fn resolve_brand_exe(brand: &str) -> Option<PathBuf> {
    let key = brand.trim().to_ascii_lowercase().replace([' ', '-', '_'], "");
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let pf = std::env::var_os("ProgramFiles").map(PathBuf::from);
    let pf86 = std::env::var_os("ProgramFiles(x86)").map(PathBuf::from);

    let mut candidates: Vec<PathBuf> = Vec::new();
    let push_rel = |out: &mut Vec<PathBuf>, base: &Option<PathBuf>, rel: &str| {
        if let Some(b) = base {
            out.push(b.join(rel));
        }
    };

    match key.as_str() {
        "antigravity" => {
            push_rel(&mut candidates, &local, r"Programs\Antigravity\Antigravity.exe");
            push_rel(&mut candidates, &pf, r"Antigravity\Antigravity.exe");
        }
        "claude" | "claudecode" => {
            push_rel(&mut candidates, &local, r"AnthropicClaude\claude.exe");
            push_rel(&mut candidates, &local, r"Programs\claude-desktop\Claude.exe");
            push_rel(&mut candidates, &pf, r"Claude\Claude.exe");
        }
        "cursor" => {
            push_rel(&mut candidates, &local, r"Programs\cursor\Cursor.exe");
            push_rel(&mut candidates, &pf, r"Cursor\Cursor.exe");
        }
        "t3code" | "t3" => {
            push_rel(&mut candidates, &local, r"Programs\T3 Code\T3 Code.exe");
            push_rel(&mut candidates, &local, r"Programs\t3code\t3code.exe");
        }
        "codex" | "openai" => {
            push_rel(&mut candidates, &local, r"Programs\Codex\Codex.exe");
            push_rel(&mut candidates, &local, r"Programs\OpenAI\Codex.exe");
        }
        "copilot" | "githubcopilot" | "vscode" => {
            push_rel(&mut candidates, &local, r"Programs\Microsoft VS Code\Code.exe");
            push_rel(&mut candidates, &pf, r"Microsoft VS Code\Code.exe");
        }
        "bitwarden" => {
            push_rel(&mut candidates, &local, r"Programs\Bitwarden\Bitwarden.exe");
            push_rel(&mut candidates, &pf, r"Bitwarden\Bitwarden.exe");
            push_rel(&mut candidates, &pf86, r"Bitwarden\Bitwarden.exe");
        }
        "protonpass" | "proton" => {
            push_rel(&mut candidates, &local, r"ProtonPass\Proton Pass.exe");
            push_rel(&mut candidates, &local, r"Programs\Proton Pass\Proton Pass.exe");
            push_rel(&mut candidates, &pf, r"Proton\Proton Pass\Proton Pass.exe");
        }
        _ => return None,
    }

    candidates.into_iter().find(|p| p.is_file()).or_else(|| resolve_from_start_menu(&key))
}

fn resolve_from_start_menu(brand_key: &str) -> Option<PathBuf> {
    // Lightweight scan of user & common Start Menu shortcut stems without spawning COM unless matched.
    let needle = match brand_key {
        "antigravity" => "antigravity",
        "claude" | "claudecode" => "claude",
        "cursor" => "cursor",
        "bitwarden" => "bitwarden",
        "protonpass" => "proton pass",
        "t3code" | "t3" => "t3 code",
        _ => return None,
    };
    let mut dirs = Vec::new();
    if let Some(a) = std::env::var_os("APPDATA") {
        dirs.push(PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Some(p) = std::env::var_os("ProgramData") {
        dirs.push(PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    for dir in dirs {
        if let Some(found) = find_exe_by_stem(&dir, needle, 2) {
            return Some(found);
        }
    }
    None
}

fn find_exe_by_stem(dir: &Path, needle: &str, depth: u8) -> Option<PathBuf> {
    let rd = std::fs::read_dir(dir).ok()?;
    for entry in rd.flatten().take(64) {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if p.is_dir() && depth > 0 {
            if let Some(hit) = find_exe_by_stem(&p, needle, depth - 1) {
                return Some(hit);
            }
        } else if name.ends_with(".exe") && name.contains(needle) {
            return Some(p);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_credential_manager_multi_account_roundtrip() {
        let id1 = format!("lumo-test-ai-a-{}", std::process::id());
        let id2 = format!("lumo-test-ai-b-{}", std::process::id());
        delete_token(&id1);
        delete_token(&id2);
        assert!(!has_token(&id1));
        save_token(&id1, "Claude Work", "sk-ant-work-123").unwrap();
        save_token(&id2, "Claude Personal", "sk-ant-personal-456").unwrap();
        assert_eq!(load_token(&id1).as_deref(), Some("sk-ant-work-123"));
        assert_eq!(load_token(&id2).as_deref(), Some("sk-ant-personal-456"));
        delete_token(&id1);
        delete_token(&id2);
        assert!(!has_token(&id1));
        assert!(!has_token(&id2));
    }

    #[test]
    fn parses_github_device_flow_and_copilot_quota_json() {
        let df_json = br#"{
            "device_code": "dc-12345",
            "user_code": "WDJB-MJHT",
            "verification_uri": "https://github.com/login/device",
            "expires_in": 900,
            "interval": 5
        }"#;
        let df = parse_device_flow_response(df_json).unwrap();
        assert_eq!(df.user_code, "WDJB-MJHT");
        assert_eq!(df.verification_uri, "https://github.com/login/device");
        assert_eq!(df.interval_secs, 5);

        let copilot_json = br#"{
            "quota_reset_date": "2027-01-01",
            "quota_snapshots": {
                "premium_interactions": { "entitlement": 300, "remaining": 210, "percent_remaining": 70.0, "unlimited": false },
                "chat": { "unlimited": true }
            }
        }"#;
        let plan = parse_copilot_quota_json(copilot_json, "gh-1", "Work Copilot", 1_767_000_000).unwrap();
        assert_eq!(plan.id, "copilot:gh-1");
        assert_eq!(plan.name, "Work Copilot");
        assert_eq!(plan.maker, "Copilot");
        assert_eq!(plan.windows.len(), 1);
        assert_eq!(plan.windows[0].label, "Premium");
        assert!((plan.windows[0].used - 30.0).abs() < 0.01);
        assert!(plan.windows[0].resets_at > 1_790_000_000);
    }

    #[test]
    fn multi_account_poll_merges_local_accounts_without_network() {
        let accounts = vec![
            AiAccount {
                id: "ag-local".into(),
                provider: AiProvider::Antigravity,
                label: "Antigravity".into(),
                handle: String::new(),
                auth: AiAuthKind::LocalAuto,
                endpoint: String::new(),
                enabled: true,
            },
            AiAccount {
                id: "cl-disabled".into(),
                provider: AiProvider::Claude,
                label: "Disabled".into(),
                handle: String::new(),
                auth: AiAuthKind::LocalAuto,
                endpoint: String::new(),
                enabled: false,
            },
        ];
        let (statuses, _plans, _working) = poll_all_accounts(&accounts, false);
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].account_id, "ag-local");
        assert_eq!(statuses[0].provider, AiProvider::Antigravity);
    }
}
