//! Native IMAP-over-TLS mail client backed by Windows Schannel and Windows Credential Manager.
//!
//! Zero third-party TLS/IMAP crates, zero plaintext passwords on disk, and zero idle RAM:
//! connections run on short-lived worker threads and drop all buffers as soon as a job finishes.
use crate::image::Pixels;
use crate::Post;
use std::collections::HashMap;
use std::ffi::c_void;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{BOOL, HRESULT, HSTRING};
use windows::Win32::Foundation::{FILETIME, SEC_E_INCOMPLETE_MESSAGE, SEC_E_OK, SEC_I_CONTINUE_NEEDED, SEC_I_CONTEXT_EXPIRED, SEC_I_RENEGOTIATE};
use windows::Win32::Security::Authentication::Identity::*;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SecHandle {
    dw_lower: usize,
    dw_upper: usize,
}

#[link(name = "secur32", kind = "raw-dylib")]
extern "system" {
    fn AcquireCredentialsHandleW(
        principal: *const u16,
        package: *const u16,
        credential_use: u32,
        logon_id: *const c_void,
        auth_data: *const c_void,
        get_key_fn: *const c_void,
        get_key_arg: *const c_void,
        cred: *mut SecHandle,
        expiry: *mut i64,
    ) -> HRESULT;
    fn InitializeSecurityContextW(
        cred: *const SecHandle,
        context: *const SecHandle,
        target_name: *const u16,
        context_req: u32,
        reserved1: u32,
        target_data_rep: u32,
        input: *const SecBufferDesc,
        reserved2: u32,
        new_context: *mut SecHandle,
        output: *mut SecBufferDesc,
        context_attr: *mut u32,
        expiry: *mut i64,
    ) -> HRESULT;
    fn EncryptMessage(context: *const SecHandle, qop: u32, message: *const SecBufferDesc, seq_no: u32) -> HRESULT;
    fn DecryptMessage(context: *const SecHandle, message: *const SecBufferDesc, seq_no: u32, qop: *mut u32) -> HRESULT;
    fn QueryContextAttributesW(context: *const SecHandle, attribute: u32, buffer: *mut c_void) -> HRESULT;
    fn DeleteSecurityContext(context: *const SecHandle) -> HRESULT;
    fn FreeCredentialsHandle(cred: *const SecHandle) -> HRESULT;
}

/// Supported mail provider presets (plus Proton Mail Bridge and Custom IMAP).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Gmail,
    Outlook,
    ICloud,
    Yahoo,
    Fastmail,
    Proton,
    Custom,
}

impl Provider {
    pub const ALL: [Provider; 7] = [
        Provider::Gmail,
        Provider::Outlook,
        Provider::ICloud,
        Provider::Yahoo,
        Provider::Fastmail,
        Provider::Proton,
        Provider::Custom,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Provider::Gmail => "Gmail",
            Provider::Outlook => "Outlook",
            Provider::ICloud => "iCloud",
            Provider::Yahoo => "Yahoo",
            Provider::Fastmail => "Fastmail",
            Provider::Proton => "Proton Mail",
            Provider::Custom => "Custom IMAP",
        }
    }

    pub const fn default_host(self) -> &'static str {
        match self {
            Provider::Gmail => "imap.gmail.com",
            Provider::Outlook => "outlook.office365.com",
            Provider::ICloud => "imap.mail.me.com",
            Provider::Yahoo => "imap.mail.yahoo.com",
            Provider::Fastmail => "imap.fastmail.com",
            Provider::Proton => "127.0.0.1",
            Provider::Custom => "",
        }
    }

    pub const fn default_port(self) -> u16 {
        match self {
            Provider::Proton => 1143,
            _ => 993,
        }
    }

    pub const fn smtp_host(self) -> &'static str {
        match self {
            Provider::Gmail => "smtp.gmail.com",
            Provider::Outlook => "smtp-mail.outlook.com",
            Provider::ICloud => "smtp.mail.me.com",
            Provider::Yahoo => "smtp.mail.yahoo.com",
            Provider::Fastmail => "smtp.fastmail.com",
            Provider::Proton => "127.0.0.1",
            Provider::Custom => "",
        }
    }

    pub const fn smtp_port(self) -> u16 {
        match self {
            Provider::Gmail | Provider::Yahoo | Provider::Fastmail => 465,
            Provider::Proton => 1025,
            Provider::Outlook | Provider::ICloud | Provider::Custom => 587,
        }
    }

    pub const fn hint(self) -> &'static str {
        match self {
            Provider::Gmail => "Use a Google App Password (myaccount.google.com/apppasswords)",
            Provider::Outlook => "Use your Outlook password or App Password with IMAP enabled",
            Provider::ICloud => "Use an Apple App-Specific Password (appleid.apple.com)",
            Provider::Yahoo => "Generate a Yahoo App Password in Account Security",
            Provider::Fastmail => "Create an IMAP App Password in Fastmail Settings",
            Provider::Proton => "Use your Proton Mail Bridge mailbox password (127.0.0.1:1143)",
            Provider::Custom => "Enter your IMAP server host (TLS port 993) and password",
        }
    }

    pub const fn setup_url(self) -> &'static str {
        match self {
            Provider::Gmail => "https://myaccount.google.com/apppasswords",
            Provider::Outlook => "https://account.live.com/proofs/manage/additional",
            Provider::ICloud => "https://account.apple.com/account/manage",
            Provider::Yahoo => "https://login.yahoo.com/account/security",
            Provider::Fastmail => "https://app.fastmail.com/settings/security/tokens",
            Provider::Proton => "https://proton.me/mail/bridge",
            Provider::Custom => "",
        }
    }

    pub const fn setup_label(self) -> &'static str {
        match self {
            Provider::Gmail => "Open Google App Passwords",
            Provider::Outlook => "Open Microsoft Security",
            Provider::ICloud => "Open Apple Account",
            Provider::Yahoo => "Open Yahoo Security",
            Provider::Fastmail => "Open Fastmail App Passwords",
            Provider::Proton => "Open Proton Mail Bridge",
            Provider::Custom => "IMAP settings",
        }
    }

    pub fn from_name(name: &str) -> Option<Provider> {
        match name.trim().to_ascii_lowercase().as_str() {
            "gmail" | "google" => Some(Provider::Gmail),
            "outlook" | "hotmail" | "live" | "microsoft" => Some(Provider::Outlook),
            "icloud" | "apple" => Some(Provider::ICloud),
            "yahoo" => Some(Provider::Yahoo),
            "fastmail" => Some(Provider::Fastmail),
            "proton" | "proton mail" | "protonmail" | "proton bridge" => Some(Provider::Proton),
            "custom" | "custom imap" | "imap" => Some(Provider::Custom),
            _ => None,
        }
    }

    pub fn infer(email: &str) -> Provider {
        let domain = email.trim().rsplit_once('@').map(|(_, d)| d.to_ascii_lowercase()).unwrap_or_default();
        match domain.as_str() {
            "gmail.com" | "googlemail.com" => Provider::Gmail,
            "outlook.com" | "hotmail.com" | "live.com" | "msn.com" | "hotmail.co.uk" | "outlook.co.uk" => Provider::Outlook,
            "icloud.com" | "me.com" | "mac.com" => Provider::ICloud,
            "yahoo.com" | "ymail.com" | "rocketmail.com" | "yahoo.co.uk" => Provider::Yahoo,
            "fastmail.com" | "fastmail.fm" | "messagingengine.com" => Provider::Fastmail,
            "proton.me" | "protonmail.com" | "protonmail.ch" | "pm.me" => Provider::Proton,
            _ => Provider::Custom,
        }
    }
}

/// Strictly identifies local loopback hosts (`127.0.0.1`, `localhost`, `::1`) where Proton Mail
/// Bridge exposes its local self-signed STARTTLS IMAP/SMTP listener.
pub fn is_loopback_host(host: &str) -> bool {
    matches!(host.trim().to_ascii_lowercase().as_str(), "127.0.0.1" | "localhost" | "::1")
}

/// Fast (`<= 150 ms`) non-blocking probe checking whether Proton Mail Bridge is actively listening
/// on its default local IMAP port (`127.0.0.1:1143`).
pub fn detect_proton_bridge() -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 1143));
    TcpStream::connect_timeout(&addr, Duration::from_millis(150)).is_ok()
}

/// Auto-detected provider metadata returned by `detect_provider(email)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProviderPreset {
    pub provider: Provider,
    pub host: &'static str,
    pub port: u16,
    pub setup_url: &'static str,
    pub setup_label: &'static str,
    pub hint: &'static str,
}

/// Auto-detect Gmail, Outlook/Hotmail/Live, iCloud/Me, Yahoo, Fastmail, or Custom IMAP from an email address.
pub fn detect_provider(email: &str) -> ProviderPreset {
    let provider = Provider::infer(email);
    ProviderPreset {
        provider,
        host: provider.default_host(),
        port: provider.default_port(),
        setup_url: provider.setup_url(),
        setup_label: provider.setup_label(),
        hint: provider.hint(),
    }
}

/// Non-secret account configuration. Passwords live exclusively in Windows Credential Manager.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub email: String,
    pub host: String,
    pub port: u16,
    pub provider: Option<Provider>,
}

impl Account {
    pub fn resolved(&self) -> (String, u16) {
        let provider = self.provider.unwrap_or_else(|| Provider::infer(&self.email));
        let host = if !self.host.trim().is_empty() {
            self.host.trim().to_string()
        } else {
            provider.default_host().to_string()
        };
        let port = if self.port != 0 { self.port } else { provider.default_port() };
        (host, port)
    }

    /// Resolve SMTP host and port (465 implicit TLS or 587 STARTTLS) from the provider preset
    /// or by deriving `smtp.<domain>` from a custom IMAP host.
    pub fn resolved_smtp(&self) -> (String, u16) {
        let provider = self.provider.unwrap_or_else(|| Provider::infer(&self.email));
        let preset_host = provider.smtp_host();
        if !preset_host.is_empty() {
            return (preset_host.to_string(), provider.smtp_port());
        }
        let imap_host = self.host.trim();
        if let Some(rest) = imap_host.strip_prefix("imap.") {
            return (format!("smtp.{rest}"), 587);
        }
        if !imap_host.is_empty() {
            return (imap_host.to_string(), 587);
        }
        let domain = self.email.trim().rsplit_once('@').map(|(_, d)| d).unwrap_or("");
        if !domain.is_empty() {
            (format!("smtp.{domain}"), 587)
        } else {
            (String::new(), 587)
        }
    }
}

/// Standard logical mail categories/folders mapped onto each provider's IMAP mailboxes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum MailFolder {
    #[default]
    Inbox,
    Starred,
    Sent,
    Archive,
    Trash,
}

impl MailFolder {
    pub const ALL: [MailFolder; 5] = [
        MailFolder::Inbox,
        MailFolder::Starred,
        MailFolder::Sent,
        MailFolder::Archive,
        MailFolder::Trash,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            MailFolder::Inbox => "Inbox",
            MailFolder::Starred => "Starred",
            MailFolder::Sent => "Sent",
            MailFolder::Archive => "Archive",
            MailFolder::Trash => "Trash",
        }
    }
}

/// Discovered server-side IMAP mailbox names for an account's special-use folders.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FolderMap {
    pub inbox: String,
    pub starred: Option<String>,
    pub sent: Option<String>,
    pub archive: Option<String>,
    pub trash: Option<String>,
}

impl FolderMap {
    pub fn mailbox_for(&self, folder: MailFolder) -> Option<&str> {
        match folder {
            MailFolder::Inbox => Some(if self.inbox.is_empty() { "INBOX" } else { &self.inbox }),
            MailFolder::Starred => self.starred.as_deref(),
            MailFolder::Sent => self.sent.as_deref(),
            MailFolder::Archive => self.archive.as_deref(),
            MailFolder::Trash => self.trash.as_deref(),
        }
    }
}

/// One mailbox message header and plain-text preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// Mailbox email address that owns this message (supports multi-account inboxes).
    pub account: String,
    pub uid: u32,
    pub from_name: String,
    pub from_email: String,
    pub subject: String,
    pub snippet: String,
    /// UTC Unix timestamp in seconds.
    pub at: i64,
    pub unread: bool,
    pub starred: bool,
    pub folder: MailFolder,
}

/// One clickable link extracted from an email body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailLink {
    pub label: String,
    pub url: String,
}

/// One structured block inside a parsed rich email body.
#[derive(Clone, Debug, PartialEq)]
pub enum MailBlock {
    Heading(String),
    Paragraph(String),
    InlineImage { cid: String, alt: String, pixels: Pixels },
    RemoteImage { url: String, alt: String },
}

/// Full parsed rich email content (MIME headers, structured paragraphs/headings, links,
/// decoded inline `cid:` images, lazy remote image URLs, attachment list, and reply/unsubscribe headers).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichBody {
    pub from_name: String,
    pub from_addr: String,
    pub to: String,
    pub cc: String,
    pub date: String,
    pub subject: String,
    /// RFC 5322 `Message-ID` for threading `In-Reply-To` / `References`.
    pub message_id: String,
    /// Parsed `Reply-To` address when present (defaults to empty -> fall back to `from_addr`).
    pub reply_to: String,
    /// HTTPS URL extracted from `List-Unsubscribe` (if any).
    pub list_unsubscribe_url: Option<String>,
    /// `mailto:` target extracted from `List-Unsubscribe` (if any).
    pub list_unsubscribe_mailto: Option<String>,
    /// `true` when `List-Unsubscribe-Post` advertises RFC 8058 one-click (`List-Unsubscribe=One-Click`).
    pub list_unsubscribe_post: bool,
    /// Clean plain-text rendering of the message (always populated).
    pub text: String,
    /// Structured paragraphs, headings, inline `cid:` images (max 720px), and remote image slots.
    pub blocks: Vec<MailBlock>,
    /// Extracted clickable links (`label`, `url`).
    pub links: Vec<MailLink>,
    /// Non-inline attachments as `(filename, decoded_bytes_len)`.
    pub attachments: Vec<(String, usize)>,
}

/// Tracks seen unread Inbox message keys (`account:uid`) across background polls so:
/// 1. The initial startup sync establishes a baseline without spamming old mail,
/// 2. Subsequent background polls emit ONLY newly arrived unread messages (`diff_new_unread`),
/// 3. Re-polling the same UID never produces a duplicate alert!
#[derive(Clone, Debug, Default)]
pub struct NewMailTracker {
    seeded: bool,
    seen: std::collections::HashSet<(String, u32)>,
}

impl NewMailTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed the latest Inbox message list and return ONLY newly arrived unread messages.
    /// First call always returns an empty `Vec` (baseline).
    pub fn ingest(&mut self, messages: &[Message]) -> Vec<Message> {
        let mut arrived = Vec::new();
        for m in messages {
            if m.folder != MailFolder::Inbox {
                continue;
            }
            let key = (m.account.trim().to_ascii_lowercase(), m.uid);
            let is_new = self.seen.insert(key);
            if self.seeded && is_new && m.unread {
                arrived.push(m.clone());
            }
        }
        if !self.seeded {
            self.seeded = true;
        }
        arrived
    }

    /// Reset baseline (e.g. when all mail accounts are disconnected).
    pub fn reset(&mut self) {
        self.seeded = false;
        self.seen.clear();
    }
}

/// Results posted back from asynchronous mail jobs.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Synced { messages: Vec<Message>, total_inbox: u32 },
    FolderSynced { folder: MailFolder, messages: Vec<Message>, total: u32 },
    /// Newly arrived unread Inbox messages detected by background mail polling (empty on initial baseline).
    NewArrivals { messages: Vec<Message> },
    Body { uid: u32, body: String },
    RichBody { uid: u32, rich: RichBody },
    RemoteImage { uid: u32, url: String, pixels: Pixels },
    Marked { uid: u32, unread: bool },
    MarkedMany { folder: MailFolder, uids: Vec<u32>, unread: bool },
    MarkedAllRead { folder: MailFolder, count: usize },
    Starred { folder: MailFolder, uid: u32, starred: bool },
    Deleted { account: String, folder: MailFolder, uids: Vec<u32>, ok: bool, err: Option<String> },
    ReplySent { uid: u32, ok: bool, err: Option<String> },
    Forwarded { uid: u32, ok: bool, err: Option<String> },
    Unsubscribed { uid: u32, ok: bool, message: String },
    Error(String),
}

// ---------------------------------------------------------------------------
// Windows Credential Manager (advapi32.dll) — zero plaintext secrets on disk.
// ---------------------------------------------------------------------------

const CRED_TYPE_GENERIC: u32 = 1;
const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;

#[repr(C)]
struct CredentialW {
    flags: u32,
    kind: u32,
    target_name: *mut u16,
    comment: *mut u16,
    last_written: FILETIME,
    credential_blob_size: u32,
    credential_blob: *mut u8,
    persist: u32,
    attribute_count: u32,
    attributes: *mut c_void,
    target_alias: *mut u16,
    user_name: *mut u16,
}

#[link(name = "advapi32")]
extern "system" {
    fn CredWriteW(credential: *const CredentialW, flags: u32) -> BOOL;
    fn CredReadW(target_name: *const u16, kind: u32, flags: u32, credential: *mut *mut CredentialW) -> BOOL;
    fn CredDeleteW(target_name: *const u16, kind: u32, flags: u32) -> BOOL;
    fn CredFree(buffer: *mut c_void);
}

fn cred_target(email: &str) -> String {
    format!("LumoShell:Mail:{}", email.trim().to_ascii_lowercase())
}

fn legacy_cred_target(email: &str) -> String {
    format!("SmoothShell:Mail:{}", email.trim().to_ascii_lowercase())
}

fn save_password_at(target: &str, user: &str, password: &str) -> std::result::Result<(), String> {
    let mut target_w: Vec<u16> = target.encode_utf16().chain([0]).collect();
    let mut user_w: Vec<u16> = user.encode_utf16().chain([0]).collect();
    let mut blob: Vec<u8> = password.as_bytes().to_vec();
    let cred = CredentialW {
        flags: 0,
        kind: CRED_TYPE_GENERIC,
        target_name: target_w.as_mut_ptr(),
        comment: std::ptr::null_mut(),
        last_written: FILETIME::default(),
        credential_blob_size: blob.len() as u32,
        credential_blob: blob.as_mut_ptr(),
        persist: CRED_PERSIST_LOCAL_MACHINE,
        attribute_count: 0,
        attributes: std::ptr::null_mut(),
        target_alias: std::ptr::null_mut(),
        user_name: user_w.as_mut_ptr(),
    };
    let ok = unsafe { CredWriteW(&cred, 0).as_bool() };
    blob.fill(0);
    if ok {
        Ok(())
    } else {
        Err("Could not save credentials to Windows Credential Manager".into())
    }
}

fn load_password_at(target: &str) -> Option<String> {
    let target_w: Vec<u16> = target.encode_utf16().chain([0]).collect();
    let mut ptr: *mut CredentialW = std::ptr::null_mut();
    let ok = unsafe { CredReadW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr).as_bool() };
    if !ok || ptr.is_null() {
        return None;
    }
    let out = unsafe {
        let c = &*ptr;
        let result = if !c.credential_blob.is_null() && c.credential_blob_size > 0 {
            let slice = std::slice::from_raw_parts(c.credential_blob, c.credential_blob_size as usize);
            String::from_utf8(slice.to_vec()).ok()
        } else {
            None
        };
        CredFree(ptr as *mut c_void);
        result
    };
    out
}

fn delete_password_at(target: &str) {
    let target_w: Vec<u16> = target.encode_utf16().chain([0]).collect();
    unsafe {
        let _ = CredDeleteW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0);
    }
}

/// Store `password` securely in Windows Credential Manager for `email`.
pub fn save_password(email: &str, password: &str) -> std::result::Result<(), String> {
    if email.trim().is_empty() {
        return Err("Email address is required".into());
    }
    save_password_at(&cred_target(email), email.trim(), password)
}

/// Retrieve the stored password for `email` from Windows Credential Manager
/// (checks `LumoShell:Mail:<email>` first and seamlessly falls back to legacy `SmoothShell:Mail:<email>`).
pub fn load_password(email: &str) -> Option<String> {
    if email.trim().is_empty() {
        return None;
    }
    load_password_at(&cred_target(email)).or_else(|| {
        let legacy = load_password_at(&legacy_cred_target(email))?;
        let _ = save_password_at(&cred_target(email), email.trim(), &legacy);
        Some(legacy)
    })
}

/// Remove stored credentials for `email` from Windows Credential Manager.
pub fn delete_password(email: &str) {
    if !email.trim().is_empty() {
        delete_password_at(&cred_target(email));
        delete_password_at(&legacy_cred_target(email));
    }
}

/// Whether Windows Credential Manager holds a saved password for `email`.
pub fn has_password(email: &str) -> bool {
    load_password(email).is_some()
}

// ---------------------------------------------------------------------------
// Native Windows Schannel TLS 1.2 / 1.3 client over std::net::TcpStream.
// ---------------------------------------------------------------------------

struct TlsStream {
    host: String,
    tcp: TcpStream,
    cred: SecHandle,
    ctx: SecHandle,
    has_ctx: bool,
    sizes: SecPkgContext_StreamSizes,
    enc_buf: Vec<u8>,
    dec_buf: Vec<u8>,
    dec_pos: usize,
    eof: bool,
}

impl Drop for TlsStream {
    fn drop(&mut self) {
        unsafe {
            if self.has_ctx {
                let _ = DeleteSecurityContext(&self.ctx);
            }
            let _ = FreeCredentialsHandle(&self.cred);
        }
    }
}

impl TlsStream {
    fn connect(host: &str, port: u16) -> std::result::Result<Self, String> {
        let addr = (host, port)
            .to_socket_addrs()
            .map_err(|e| format!("Could not resolve {host}: {e}"))?
            .next()
            .ok_or_else(|| format!("No address found for {host}"))?;
        let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(6)).map_err(|e| format!("Could not connect to {host}:{port}: {e}"))?;
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(8)));
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(8)));
        Self::upgrade(tcp, host)
    }

    /// Upgrade an existing `TcpStream` to Windows Schannel TLS 1.2/1.3 (supports both implicit
    /// TLS on port 993/465 and STARTTLS upgrade on SMTP port 587 / Proton Bridge 1143 & 1025).
    ///
    /// Strictly accepts self-signed local certificates ONLY when `host` is a loopback address
    /// (`127.0.0.1` / `localhost` / `::1`, e.g. Proton Mail Bridge); ALL remote hosts require full
    /// `SCH_CRED_AUTO_CRED_VALIDATION`.
    fn upgrade(tcp: TcpStream, host: &str) -> std::result::Result<Self, String> {
        let validation = if is_loopback_host(host) {
            SCH_CRED_MANUAL_CRED_VALIDATION
        } else {
            SCH_CRED_AUTO_CRED_VALIDATION
        };
        let mut sch = SCH_CREDENTIALS {
            dwVersion: SCH_CREDENTIALS_VERSION,
            dwFlags: (validation | SCH_CRED_NO_DEFAULT_CREDS | SCH_USE_STRONG_CRYPTO).0,
            ..Default::default()
        };
        let mut cred = SecHandle::default();
        let st = unsafe {
            AcquireCredentialsHandleW(
                std::ptr::null(),
                UNISP_NAME_W.0,
                SECPKG_CRED_OUTBOUND.0,
                std::ptr::null(),
                &mut sch as *mut _ as *const c_void,
                std::ptr::null(),
                std::ptr::null(),
                &mut cred,
                std::ptr::null_mut(),
            )
        };
        if st != SEC_E_OK {
            return Err(format!("TLS credentials failed ({:#x})", st.0 as u32));
        }

        let mut stream = TlsStream {
            host: host.to_string(),
            tcp,
            cred,
            ctx: SecHandle::default(),
            has_ctx: false,
            sizes: SecPkgContext_StreamSizes::default(),
            enc_buf: Vec::with_capacity(16 * 1024),
            dec_buf: Vec::new(),
            dec_pos: 0,
            eof: false,
        };
        stream.handshake()?;
        Ok(stream)
    }

    fn handshake(&mut self) -> std::result::Result<(), String> {
        let target = HSTRING::from(self.host.as_str());
        let flags = (ISC_REQ_SEQUENCE_DETECT | ISC_REQ_REPLAY_DETECT | ISC_REQ_CONFIDENTIALITY | ISC_REQ_ALLOCATE_MEMORY | ISC_REQ_STREAM | ISC_REQ_USE_SUPPLIED_CREDS).0;
        let mut out_attrs = 0u32;

        // First leg (ClientHello): no input buffer yet.
        let mut out_bufs = [SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_TOKEN, pvBuffer: std::ptr::null_mut() }];
        let mut out_desc = SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: 1, pBuffers: out_bufs.as_mut_ptr() };
        let status = unsafe {
            InitializeSecurityContextW(
                &self.cred,
                std::ptr::null(),
                target.as_ptr(),
                flags,
                0,
                0,
                std::ptr::null(),
                0,
                &mut self.ctx,
                &mut out_desc,
                &mut out_attrs,
                std::ptr::null_mut(),
            )
        };
        if status != SEC_I_CONTINUE_NEEDED && status != SEC_E_OK {
            return Err(format!("TLS handshake start failed ({:#x})", status.0 as u32));
        }
        self.has_ctx = true;
        self.flush_token(&mut out_bufs[0])?;
        self.handshake_loop(status, false)
    }

    fn handshake_loop(&mut self, mut status: HRESULT, mut allow_empty_once: bool) -> std::result::Result<(), String> {
        let target = HSTRING::from(self.host.as_str());
        let flags = (ISC_REQ_SEQUENCE_DETECT | ISC_REQ_REPLAY_DETECT | ISC_REQ_CONFIDENTIALITY | ISC_REQ_ALLOCATE_MEMORY | ISC_REQ_STREAM | ISC_REQ_USE_SUPPLIED_CREDS).0;
        let mut out_attrs = 0u32;

        while status == SEC_I_CONTINUE_NEEDED || status == SEC_E_INCOMPLETE_MESSAGE {
            if (!allow_empty_once && self.enc_buf.is_empty()) || status == SEC_E_INCOMPLETE_MESSAGE {
                self.read_more_encrypted()?;
            }
            allow_empty_once = false;
            let mut in_bufs = [
                SecBuffer { cbBuffer: self.enc_buf.len() as u32, BufferType: SECBUFFER_TOKEN, pvBuffer: self.enc_buf.as_mut_ptr() as *mut c_void },
                SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: std::ptr::null_mut() },
            ];
            let in_desc = SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: 2, pBuffers: in_bufs.as_mut_ptr() };
            let mut out_bufs = [
                SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_TOKEN, pvBuffer: std::ptr::null_mut() },
                SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_ALERT, pvBuffer: std::ptr::null_mut() },
            ];
            let mut out_desc = SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: 2, pBuffers: out_bufs.as_mut_ptr() };

            status = unsafe {
                InitializeSecurityContextW(
                    &self.cred,
                    &self.ctx,
                    target.as_ptr(),
                    flags,
                    0,
                    0,
                    &in_desc,
                    0,
                    &mut self.ctx,
                    &mut out_desc,
                    &mut out_attrs,
                    std::ptr::null_mut(),
                )
            };

            if status == SEC_E_INCOMPLETE_MESSAGE {
                for b in &mut out_bufs {
                    free_sec_buf(b);
                }
                continue;
            }
            let flush_res = self.flush_token(&mut out_bufs[0]);
            free_sec_buf(&mut out_bufs[1]);
            flush_res?;

            if status == SEC_E_OK || status == SEC_I_CONTINUE_NEEDED {
                if in_bufs[1].BufferType == SECBUFFER_EXTRA && in_bufs[1].cbBuffer > 0 {
                    let extra = in_bufs[1].cbBuffer as usize;
                    let start = self.enc_buf.len().saturating_sub(extra);
                    self.enc_buf.drain(..start);
                } else {
                    self.enc_buf.clear();
                }
            } else {
                return Err(format!("TLS handshake failed ({:#x})", status.0 as u32));
            }
        }

        let qst = unsafe { QueryContextAttributesW(&self.ctx, SECPKG_ATTR_STREAM_SIZES.0, &mut self.sizes as *mut _ as *mut c_void) };
        if qst != SEC_E_OK {
            return Err(format!("TLS stream sizes query failed ({:#x})", qst.0 as u32));
        }
        Ok(())
    }

    fn flush_token(&mut self, buf: &mut SecBuffer) -> std::result::Result<(), String> {
        let res = if !buf.pvBuffer.is_null() && buf.cbBuffer > 0 {
            let data = unsafe { std::slice::from_raw_parts(buf.pvBuffer as *const u8, buf.cbBuffer as usize) };
            self.tcp.write_all(data).map_err(|e| format!("TLS write failed: {e}"))
        } else {
            Ok(())
        };
        free_sec_buf(buf);
        res
    }

    fn read_more_encrypted(&mut self) -> std::result::Result<(), String> {
        let mut tmp = [0u8; 8192];
        let n = self.tcp.read(&mut tmp).map_err(|e| format!("TLS read failed: {e}"))?;
        if n == 0 {
            return Err("Connection closed by server".into());
        }
        self.enc_buf.extend_from_slice(&tmp[..n]);
        Ok(())
    }

    fn write_all(&mut self, mut data: &[u8]) -> std::result::Result<(), String> {
        let max_chunk = (self.sizes.cbMaximumMessage as usize).clamp(1024, 16384);
        let hdr = self.sizes.cbHeader as usize;
        let trl = self.sizes.cbTrailer as usize;
        let mut frame = vec![0u8; hdr + max_chunk + trl];
        while !data.is_empty() {
            let n = data.len().min(max_chunk);
            frame[hdr..hdr + n].copy_from_slice(&data[..n]);
            let mut bufs = [
                SecBuffer { cbBuffer: hdr as u32, BufferType: SECBUFFER_STREAM_HEADER, pvBuffer: frame.as_mut_ptr() as *mut c_void },
                SecBuffer { cbBuffer: n as u32, BufferType: SECBUFFER_DATA, pvBuffer: unsafe { frame.as_mut_ptr().add(hdr) } as *mut c_void },
                SecBuffer { cbBuffer: trl as u32, BufferType: SECBUFFER_STREAM_TRAILER, pvBuffer: unsafe { frame.as_mut_ptr().add(hdr + n) } as *mut c_void },
                SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: std::ptr::null_mut() },
            ];
            let desc = SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: 4, pBuffers: bufs.as_mut_ptr() };
            let st = unsafe { EncryptMessage(&self.ctx, 0, &desc, 0) };
            if st != SEC_E_OK {
                return Err(format!("TLS encrypt failed ({:#x})", st.0 as u32));
            }
            let total = (bufs[0].cbBuffer + bufs[1].cbBuffer + bufs[2].cbBuffer) as usize;
            self.tcp.write_all(&frame[..total]).map_err(|e| format!("TLS send failed: {e}"))?;
            data = &data[n..];
        }
        Ok(())
    }

    fn fill_decrypted(&mut self) -> std::result::Result<usize, String> {
        if self.dec_pos < self.dec_buf.len() {
            return Ok(self.dec_buf.len() - self.dec_pos);
        }
        self.dec_buf.clear();
        self.dec_pos = 0;
        if self.eof {
            return Ok(0);
        }
        loop {
            if self.enc_buf.is_empty() {
                let mut tmp = [0u8; 8192];
                let n = self.tcp.read(&mut tmp).map_err(|e| format!("TLS read failed: {e}"))?;
                if n == 0 {
                    self.eof = true;
                    return Ok(0);
                }
                self.enc_buf.extend_from_slice(&tmp[..n]);
            }
            let mut bufs = [
                SecBuffer { cbBuffer: self.enc_buf.len() as u32, BufferType: SECBUFFER_DATA, pvBuffer: self.enc_buf.as_mut_ptr() as *mut c_void },
                SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: std::ptr::null_mut() },
                SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: std::ptr::null_mut() },
                SecBuffer { cbBuffer: 0, BufferType: SECBUFFER_EMPTY, pvBuffer: std::ptr::null_mut() },
            ];
            let desc = SecBufferDesc { ulVersion: SECBUFFER_VERSION, cBuffers: 4, pBuffers: bufs.as_mut_ptr() };
            let st = unsafe { DecryptMessage(&self.ctx, &desc, 0, std::ptr::null_mut()) };
            if st == SEC_E_INCOMPLETE_MESSAGE {
                let mut tmp = [0u8; 8192];
                let n = self.tcp.read(&mut tmp).map_err(|e| format!("TLS read failed: {e}"))?;
                if n == 0 {
                    self.eof = true;
                    return Ok(0);
                }
                self.enc_buf.extend_from_slice(&tmp[..n]);
                continue;
            }
            if st == SEC_I_CONTEXT_EXPIRED {
                self.eof = true;
                self.enc_buf.clear();
                return Ok(0);
            }
            if st != SEC_E_OK && st != SEC_I_RENEGOTIATE {
                return Err(format!("TLS decrypt failed ({:#x})", st.0 as u32));
            }
            let mut data_slice = None;
            let mut extra_len = 0usize;
            for b in &bufs {
                if b.BufferType == SECBUFFER_DATA && b.cbBuffer > 0 && !b.pvBuffer.is_null() {
                    let off = (b.pvBuffer as usize).saturating_sub(self.enc_buf.as_ptr() as usize);
                    let len = b.cbBuffer as usize;
                    if off + len <= self.enc_buf.len() {
                        data_slice = Some((off, len));
                    }
                } else if b.BufferType == SECBUFFER_EXTRA && b.cbBuffer > 0 {
                    extra_len = b.cbBuffer as usize;
                }
            }
            if let Some((off, len)) = data_slice {
                self.dec_buf.extend_from_slice(&self.enc_buf[off..off + len]);
            }
            if extra_len > 0 && extra_len <= self.enc_buf.len() {
                let start = self.enc_buf.len() - extra_len;
                self.enc_buf.drain(..start);
            } else {
                self.enc_buf.clear();
            }
            if st == SEC_I_RENEGOTIATE {
                // TLS 1.3 NewSessionTicket / renegotiation: pass extra bytes back through InitializeSecurityContextW.
                self.handshake_loop(SEC_I_CONTINUE_NEEDED, self.enc_buf.is_empty())?;
                if !self.dec_buf.is_empty() {
                    return Ok(self.dec_buf.len());
                }
                continue;
            }
            if !self.dec_buf.is_empty() {
                return Ok(self.dec_buf.len());
            }
        }
    }

    fn read_line(&mut self) -> std::result::Result<String, String> {
        let mut line = Vec::with_capacity(128);
        loop {
            if self.dec_pos >= self.dec_buf.len() && self.fill_decrypted()? == 0 {
                if line.is_empty() {
                    return Err("Unexpected end of IMAP stream".into());
                }
                break;
            }
            if let Some(rel) = self.dec_buf[self.dec_pos..].iter().position(|b| *b == b'\n') {
                line.extend_from_slice(&self.dec_buf[self.dec_pos..self.dec_pos + rel + 1]);
                self.dec_pos += rel + 1;
                break;
            } else {
                line.extend_from_slice(&self.dec_buf[self.dec_pos..]);
                self.dec_pos = self.dec_buf.len();
            }
            if line.len() > 256 * 1024 {
                return Err("IMAP line too long".into());
            }
        }
        while matches!(line.last(), Some(b'\n' | b'\r')) {
            line.pop();
        }
        Ok(String::from_utf8_lossy(&line).into_owned())
    }

    fn read_exact(&mut self, n: usize) -> std::result::Result<Vec<u8>, String> {
        if n > 2 * 1024 * 1024 {
            return Err("IMAP literal too large".into());
        }
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            if self.dec_pos >= self.dec_buf.len() && self.fill_decrypted()? == 0 {
                return Err("Unexpected EOF while reading IMAP literal".into());
            }
            let avail = self.dec_buf.len() - self.dec_pos;
            let take = avail.min(n - out.len());
            out.extend_from_slice(&self.dec_buf[self.dec_pos..self.dec_pos + take]);
            self.dec_pos += take;
        }
        Ok(out)
    }
}

fn free_sec_buf(buf: &mut SecBuffer) {
    if !buf.pvBuffer.is_null() {
        unsafe {
            let _ = FreeContextBuffer(buf.pvBuffer);
        }
        buf.pvBuffer = std::ptr::null_mut();
        buf.cbBuffer = 0;
    }
}

// ---------------------------------------------------------------------------
// Minimal IMAP4rev1 client + parser.
// ---------------------------------------------------------------------------

struct Imap {
    tls: TlsStream,
    tag: u32,
    caps: String,
}

#[derive(Debug)]
struct ImapItem {
    line: String,
    literals: Vec<Vec<u8>>,
}

fn read_plain_imap_line(tcp: &mut TcpStream) -> std::result::Result<String, String> {
    let mut buf = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    loop {
        let n = tcp.read(&mut byte).map_err(|e| format!("IMAP read failed: {e}"))?;
        if n == 0 {
            return Err("IMAP server closed connection before STARTTLS".into());
        }
        buf.push(byte[0]);
        if byte[0] == b'\n' || buf.len() >= 8192 {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&buf).trim_end_matches(['\r', '\n']).to_string())
}

impl Imap {
    fn connect(host: &str, port: u16) -> std::result::Result<Self, String> {
        // Proton Mail Bridge (127.0.0.1:1143) and standard IMAP port 143 negotiate STARTTLS first.
        if port == 1143 || port == 143 {
            let addr = (host, port)
                .to_socket_addrs()
                .map_err(|e| format!("Could not resolve {host}: {e}"))?
                .next()
                .ok_or_else(|| format!("No address found for {host}"))?;
            let mut tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(6))
                .map_err(|e| format!("Could not connect to {host}:{port}: {e}"))?;
            let _ = tcp.set_read_timeout(Some(Duration::from_secs(8)));
            let _ = tcp.set_write_timeout(Some(Duration::from_secs(8)));
            let greeting = read_plain_imap_line(&mut tcp)?;
            if !greeting.starts_with("* OK") && !greeting.starts_with("* PREAUTH") {
                return Err(format!("Unexpected IMAP greeting: {greeting}"));
            }
            tcp.write_all(b"A0000 STARTTLS\r\n").map_err(|e| format!("IMAP STARTTLS write failed: {e}"))?;
            loop {
                let line = read_plain_imap_line(&mut tcp)?;
                if let Some(rest) = line.strip_prefix("A0000 ") {
                    if !rest.starts_with("OK") {
                        return Err(format!("IMAP STARTTLS rejected: {rest}"));
                    }
                    break;
                }
            }
            let tls = TlsStream::upgrade(tcp, host)?;
            return Ok(Imap { tls, tag: 0, caps: greeting });
        }

        let mut tls = TlsStream::connect(host, port)?;
        let greeting = tls.read_line()?;
        if !greeting.starts_with("* OK") && !greeting.starts_with("* PREAUTH") {
            return Err(format!("Unexpected IMAP greeting: {greeting}"));
        }
        Ok(Imap { tls, tag: 0, caps: greeting })
    }

    fn has_capability(&mut self, token: &str) -> bool {
        let needle = format!(" {} ", token.to_ascii_uppercase());
        let check = |s: &str| {
            let norm = format!(" {} ", s.to_ascii_uppercase().replace(['[', ']'], " "));
            norm.contains(&needle)
        };
        if check(&self.caps) {
            return true;
        }
        if let Ok(items) = self.command("CAPABILITY") {
            for it in items {
                if it.line.to_ascii_uppercase().starts_with("* CAPABILITY") {
                    self.caps.push(' ');
                    self.caps.push_str(&it.line);
                }
            }
        }
        check(&self.caps)
    }

    fn next_tag(&mut self) -> String {
        self.tag += 1;
        format!("A{:04}", self.tag)
    }

    fn command(&mut self, cmd: &str) -> std::result::Result<Vec<ImapItem>, String> {
        let tag = self.next_tag();
        self.tls.write_all(format!("{tag} {cmd}\r\n").as_bytes())?;
        self.read_response(&tag)
    }

    fn read_response(&mut self, tag: &str) -> std::result::Result<Vec<ImapItem>, String> {
        let mut items = Vec::new();
        loop {
            let mut full_line = self.tls.read_line()?;
            let mut literals = Vec::new();
            while let Some(len) = trailing_literal_len(&full_line) {
                let bytes = self.tls.read_exact(len)?;
                literals.push(bytes);
                let cont = self.tls.read_line()?;
                full_line.push(' ');
                full_line.push_str(&cont);
            }
            if let Some(rest) = full_line.strip_prefix(tag).and_then(|s| s.strip_prefix(' ')) {
                if rest.starts_with("OK") {
                    return Ok(items);
                }
                let msg = rest.strip_prefix("NO ").or_else(|| rest.strip_prefix("BAD ")).unwrap_or(rest);
                return Err(msg.trim().to_string());
            }
            items.push(ImapItem { line: full_line, literals });
        }
    }

    fn login(&mut self, email: &str, password: &str) -> std::result::Result<(), String> {
        let cmd = format!("LOGIN {} {}", imap_quote(email), imap_quote(password));
        self.command(&cmd).map(|_| ()).map_err(|e| {
            if e.to_ascii_lowercase().contains("auth") || e.to_ascii_lowercase().contains("login") || e.to_ascii_lowercase().contains("credentials") || e.to_ascii_lowercase().contains("invalid") {
                format!("Sign-in failed: {e}")
            } else {
                e
            }
        })
    }

    fn select_mailbox(&mut self, mailbox: &str, read_only: bool) -> std::result::Result<u32, String> {
        let verb = if read_only { "EXAMINE" } else { "SELECT" };
        let cmd = if mailbox.eq_ignore_ascii_case("INBOX") {
            format!("{verb} INBOX")
        } else {
            format!("{verb} {}", imap_quote(mailbox))
        };
        let items = self.command(&cmd)?;
        let mut exists = 0u32;
        for item in items {
            let parts: Vec<&str> = item.line.split_whitespace().collect();
            if parts.len() >= 3 && parts[0] == "*" && parts[2].eq_ignore_ascii_case("EXISTS") {
                exists = parts[1].parse().unwrap_or(0);
            }
        }
        Ok(exists)
    }

    fn list_folders(&mut self) -> FolderMap {
        let items = self.command("LIST \"\" \"*\"").unwrap_or_default();
        let mut map = parse_list_items(&items);
        if map.sent.is_none() && map.trash.is_none() && map.starred.is_none() {
            if let Ok(xitems) = self.command("XLIST \"\" \"*\"") {
                let xmap = parse_list_items(&xitems);
                if map.sent.is_none() {
                    map.sent = xmap.sent;
                }
                if map.trash.is_none() {
                    map.trash = xmap.trash;
                }
                if map.archive.is_none() {
                    map.archive = xmap.archive;
                }
                if map.starred.is_none() {
                    map.starred = xmap.starred;
                }
            }
        }
        map
    }

    fn fetch_recent(
        &mut self,
        total: u32,
        max: usize,
        folder: MailFolder,
        own_email: &str,
        cached: &[Message],
    ) -> std::result::Result<Vec<Message>, String> {
        if total == 0 || max == 0 {
            return Ok(vec![]);
        }
        let count = (max as u32).min(total);
        let start = total - count + 1;
        // Fast incremental path: when we have cached headers for this folder, fetch ONLY tiny
        // `(UID FLAGS)` first (< 1 KB) and download headers+snippets ONLY for genuinely new UIDs!
        if !cached.is_empty() {
            if let Ok(flag_items) = self.command(&format!("FETCH {start}:{total} (UID FLAGS)")) {
                let mut by_uid: HashMap<u32, Message> = cached.iter().cloned().map(|m| (m.uid, m)).collect();
                let mut kept: Vec<Message> = Vec::with_capacity(count as usize);
                let mut missing: Vec<u32> = Vec::new();
                for it in &flag_items {
                    if let Some(uid) = extract_u32_field(&it.line, "UID ") {
                        let flags = extract_paren_field(&it.line, "FLAGS ").unwrap_or_default().to_ascii_lowercase();
                        let unread = !flags.contains("\\seen");
                        let starred = flags.contains("\\flagged");
                        if let Some(mut m) = by_uid.remove(&uid) {
                            m.unread = unread;
                            m.starred = starred;
                            m.folder = folder;
                            kept.push(m);
                        } else {
                            missing.push(uid);
                        }
                    }
                }
                if !kept.is_empty() || !missing.is_empty() {
                    if !missing.is_empty() {
                        let set = compress_uids(&missing);
                        let cmd = format!(
                            "UID FETCH {set} (UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM TO SUBJECT DATE)] BODY.PEEK[TEXT]<0.256>)"
                        );
                        if let Ok(items) = self.command(&cmd) {
                            kept.extend(items.iter().filter_map(|it| parse_fetch_item_for(it, folder, own_email)));
                        }
                    }
                    kept.sort_by_key(|m| (std::cmp::Reverse(m.at), std::cmp::Reverse(m.uid)));
                    kept.truncate(max);
                    return Ok(kept);
                }
            }
        }
        let cmd = format!("FETCH {start}:{total} (UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM TO SUBJECT DATE)] BODY.PEEK[TEXT]<0.256>)");
        let items = self.command(&cmd)?;
        let mut msgs: Vec<Message> = items
            .iter()
            .filter_map(|it| parse_fetch_item_for(it, folder, own_email))
            .collect();
        msgs.sort_by_key(|m| (std::cmp::Reverse(m.at), std::cmp::Reverse(m.uid)));
        Ok(msgs)
    }

    fn uid_search(&mut self, criteria: &str) -> std::result::Result<Vec<u32>, String> {
        let items = self.command(&format!("UID SEARCH {criteria}"))?;
        let mut uids = Vec::new();
        for item in items {
            let upper = item.line.to_ascii_uppercase();
            if let Some(rest) = upper.strip_prefix("* SEARCH") {
                for tok in rest.split_whitespace() {
                    if let Ok(u) = tok.parse::<u32>() {
                        uids.push(u);
                    }
                }
            }
        }
        Ok(uids)
    }

    fn fetch_by_uids(&mut self, uids: &[u32], max: usize, folder: MailFolder, own_email: &str) -> std::result::Result<Vec<Message>, String> {
        if uids.is_empty() || max == 0 {
            return Ok(vec![]);
        }
        let mut sorted = uids.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        let take_from = sorted.len().saturating_sub(max);
        let slice = &sorted[take_from..];
        let set = compress_uids(slice);
        if set.is_empty() {
            return Ok(vec![]);
        }
        let cmd = format!("UID FETCH {set} (UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM TO SUBJECT DATE)] BODY.PEEK[TEXT]<0.256>)");
        let items = self.command(&cmd)?;
        let mut msgs: Vec<Message> = items
            .iter()
            .filter_map(|it| parse_fetch_item_for(it, folder, own_email))
            .collect();
        msgs.sort_by_key(|m| (std::cmp::Reverse(m.at), std::cmp::Reverse(m.uid)));
        Ok(msgs)
    }

    fn fetch_body(&mut self, uid: u32) -> std::result::Result<String, String> {
        let items = self.command(&format!("UID FETCH {uid} (BODY.PEEK[TEXT]<0.12288>)"))?;
        let raw = items
            .into_iter()
            .find_map(|it| it.literals.into_iter().next())
            .unwrap_or_default();
        Ok(extract_readable_text(&raw, 4096))
    }

    /// Fetch the full RFC 5322 / MIME message (`BODY.PEEK[]`, bounded to 1.5 MB so RAM stays < 20 MB)
    /// and parse headers, structured paragraphs, links, inline `cid:` images, remote image URLs,
    /// and attachments.
    fn fetch_rich(&mut self, uid: u32) -> std::result::Result<RichBody, String> {
        const MAX_MSG_BYTES: usize = 1_536 * 1024;
        let items = self.command(&format!("UID FETCH {uid} (BODY.PEEK[]<0.{MAX_MSG_BYTES}>)"))?;
        let raw = items
            .into_iter()
            .find_map(|it| it.literals.into_iter().next())
            .unwrap_or_default();
        Ok(parse_rich_mime(&raw))
    }

    fn mark_seen_uids(&mut self, uids: &[u32], seen: bool) -> std::result::Result<(), String> {
        let set = compress_uids(uids);
        if set.is_empty() {
            return Ok(());
        }
        let op = if seen { "+FLAGS.SILENT" } else { "-FLAGS.SILENT" };
        self.command(&format!("UID STORE {set} {op} (\\Seen)")).map(|_| ())
    }

    fn set_flagged_uid(&mut self, uid: u32, flagged: bool) -> std::result::Result<(), String> {
        let op = if flagged { "+FLAGS.SILENT" } else { "-FLAGS.SILENT" };
        self.command(&format!("UID STORE {uid} {op} (\\Flagged)")).map(|_| ())
    }

    fn delete_uids(&mut self, uids: &[u32], folder: MailFolder, trash_mailbox: Option<&str>) -> std::result::Result<(), String> {
        let set = compress_uids(uids);
        if set.is_empty() {
            return Ok(());
        }
        let permanent = folder == MailFolder::Trash;
        let has_move = !permanent && trash_mailbox.is_some() && self.has_capability("MOVE");
        let has_uidplus = self.has_capability("UIDPLUS");
        let plan = build_delete_commands(&set, folder, trash_mailbox, has_move, has_uidplus);
        if plan.move_cmd.is_some() {
            // Try RFC 6851 UID MOVE first (best path on Gmail & Outlook); if rejected, fall back cleanly.
            let mv = plan.move_cmd.as_deref().unwrap();
            if let Some(unstar) = plan.pre_clear_flag.as_deref() {
                let _ = self.command(unstar);
            }
            if self.command(mv).is_ok() {
                return Ok(());
            }
            let fallback = build_delete_commands(&set, folder, trash_mailbox, false, has_uidplus);
            for cmd in &fallback.fallback_cmds {
                self.command(cmd)?;
            }
            if let Some(exp) = fallback.expunge_cmd.as_deref() {
                if self.command(exp).is_err() && exp != "EXPUNGE" {
                    let _ = self.command("EXPUNGE");
                }
            }
            return Ok(());
        }
        if let Some(unstar) = plan.pre_clear_flag.as_deref() {
            let _ = self.command(unstar);
        }
        for cmd in &plan.fallback_cmds {
            self.command(cmd)?;
        }
        if let Some(exp) = plan.expunge_cmd.as_deref() {
            if self.command(exp).is_err() && exp != "EXPUNGE" {
                let _ = self.command("EXPUNGE");
            }
        }
        Ok(())
    }

    fn logout(mut self) {
        let _ = self.command("LOGOUT");
    }
}

// ---------------------------------------------------------------------------
// Persistent per-account IMAP session pool (55s idle TTL so half-closed Gmail/
// Outlook sockets are dropped proactively instead of stalling for a timeout).
// ---------------------------------------------------------------------------

const SESSION_IDLE_TTL: Duration = Duration::from_secs(55);

struct PooledSession {
    imap: Imap,
    selected: Option<(String, bool)>,
    last_used: Instant,
}

impl PooledSession {
    fn select(&mut self, mailbox: &str, read_only: bool, force_refresh: bool) -> std::result::Result<u32, String> {
        if !force_refresh {
            if let Some((cur, ro)) = &self.selected {
                if cur.eq_ignore_ascii_case(mailbox) && (!*ro || read_only) {
                    return Ok(0);
                }
            }
        }
        let exists = self.imap.select_mailbox(mailbox, read_only)?;
        self.selected = Some((mailbox.to_string(), read_only));
        Ok(exists)
    }
}

type AccountSlot = Arc<Mutex<Option<PooledSession>>>;

fn session_pool() -> &'static Mutex<HashMap<String, AccountSlot>> {
    static POOL: OnceLock<Mutex<HashMap<String, AccountSlot>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

static REAPER_RUNNING: AtomicBool = AtomicBool::new(false);

fn ensure_idle_reaper() {
    if REAPER_RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }
    crate::util::thread("mail-pool-reap", || {
        loop {
            std::thread::sleep(Duration::from_secs(45));
            let slots: Vec<AccountSlot> = session_pool()
                .lock()
                .map(|m| m.values().cloned().collect())
                .unwrap_or_default();
            let mut any_alive = false;
            for slot in slots {
                if let Ok(mut guard) = slot.try_lock() {
                    if let Some(sess) = guard.as_ref() {
                        if sess.last_used.elapsed() >= SESSION_IDLE_TTL {
                            if let Some(old) = guard.take() {
                                old.imap.logout();
                            }
                        } else {
                            any_alive = true;
                        }
                    }
                } else {
                    any_alive = true;
                }
            }
            if !any_alive {
                REAPER_RUNNING.store(false, Ordering::Release);
                break;
            }
        }
    });
}

/// Immediately close all warm IMAP connections and drop their TLS buffers (e.g. when closing Mail
/// or reclaiming idle memory).
pub fn close_sessions() {
    let slots: Vec<AccountSlot> = session_pool()
        .lock()
        .map(|m| m.values().cloned().collect())
        .unwrap_or_default();
    for slot in slots {
        if let Ok(mut guard) = slot.lock() {
            if let Some(old) = guard.take() {
                old.imap.logout();
            }
        }
    }
}

fn is_auth_error(msg: &str) -> bool {
    let low = msg.to_ascii_lowercase();
    low.contains("sign-in failed") || low.contains("auth") || low.contains("invalid credentials") || low.contains("application-specific password")
}

/// Execute `op` on a warm persistent IMAP session for `account`, reconnecting transparently once
/// if a cached socket dropped or timed out.
fn with_session<T>(
    account: &Account,
    password: &str,
    mut op: impl FnMut(&mut PooledSession) -> std::result::Result<T, String>,
) -> std::result::Result<T, String> {
    let (host, port) = account.resolved();
    if host.is_empty() {
        return Err("IMAP server host is required".into());
    }
    let email = account.email.trim();
    if email.is_empty() || password.is_empty() {
        return Err("Email and app password are required".into());
    }
    let key = account_cache_key(account);
    let slot = {
        let mut pool = session_pool().lock().map_err(|_| "Mail pool lock poisoned".to_string())?;
        pool.entry(key).or_insert_with(|| Arc::new(Mutex::new(None))).clone()
    };
    let mut guard = slot.lock().map_err(|_| "Mail session lock poisoned".to_string())?;

    // Drop expired idle session before reusing.
    if guard.as_ref().is_some_and(|s| s.last_used.elapsed() >= SESSION_IDLE_TTL) {
        if let Some(old) = guard.take() {
            old.imap.logout();
        }
    }

    let reused = guard.is_some();
    if guard.is_none() {
        let mut imap = Imap::connect(&host, port)?;
        imap.login(email, password)?;
        *guard = Some(PooledSession { imap, selected: None, last_used: Instant::now() });
    }

    let first_res = {
        let sess = guard.as_mut().unwrap();
        let res = op(sess);
        if res.is_ok() {
            sess.last_used = Instant::now();
        }
        res
    };

    match first_res {
        Ok(val) => {
            ensure_idle_reaper();
            Ok(val)
        }
        Err(err) if reused && !is_auth_error(&err) => {
            // Reused socket likely dropped on the server side — reconnect cleanly ONCE and retry.
            *guard = None;
            let mut imap = Imap::connect(&host, port)?;
            imap.login(email, password)?;
            let mut fresh = PooledSession { imap, selected: None, last_used: Instant::now() };
            let res = op(&mut fresh);
            match res {
                Ok(val) => {
                    fresh.last_used = Instant::now();
                    *guard = Some(fresh);
                    ensure_idle_reaper();
                    Ok(val)
                }
                Err(e) => {
                    *guard = None;
                    Err(e)
                }
            }
        }
        Err(err) => {
            // Drop potentially desynchronized connection after protocol/IO errors.
            *guard = None;
            Err(err)
        }
    }
}

/// Per-account cache of discovered RFC 6154 special-use mailboxes so switching folders is instant.
fn folder_cache() -> &'static Mutex<HashMap<String, FolderMap>> {
    static CACHE: OnceLock<Mutex<HashMap<String, FolderMap>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn account_cache_key(account: &Account) -> String {
    let (host, port) = account.resolved();
    format!("{}@{host}:{port}", account.email.trim().to_ascii_lowercase())
}

fn cached_or_discover_folders(imap: &mut Imap, account: &Account) -> FolderMap {
    let key = account_cache_key(account);
    if let Ok(guard) = folder_cache().lock() {
        if let Some(map) = guard.get(&key) {
            return map.clone();
        }
    }
    let map = imap.list_folders();
    if let Ok(mut guard) = folder_cache().lock() {
        if guard.len() > 16 {
            guard.clear();
        }
        guard.insert(key, map.clone());
    }
    map
}

/// Compress a slice of IMAP UIDs into compact RFC 3501 sequence set notation (`"1,3:5,9"`).
pub fn compress_uids(uids: &[u32]) -> String {
    let mut vals: Vec<u32> = uids.iter().copied().filter(|&u| u > 0).collect();
    if vals.is_empty() {
        return String::new();
    }
    vals.sort_unstable();
    vals.dedup();
    let mut parts: Vec<String> = Vec::new();
    let mut start = vals[0];
    let mut prev = vals[0];
    for &u in &vals[1..] {
        if u == prev.saturating_add(1) {
            prev = u;
        } else {
            parts.push(if start == prev { format!("{start}") } else { format!("{start}:{prev}") });
            start = u;
            prev = u;
        }
    }
    parts.push(if start == prev { format!("{start}") } else { format!("{start}:{prev}") });
    parts.join(",")
}

/// Parse one `* LIST (\HasNoChildren \Sent) "/" "[Gmail]/Sent Mail"` line (or IMAP literal mailbox
/// name) into `(flags_lower, mailbox_name)`.
fn parse_list_line(line: &str, literal: Option<&[u8]>) -> Option<(String, String)> {
    let rest = line.strip_prefix("* ")?;
    let after_verb = if rest.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("LIST ")) {
        rest[5..].trim_start()
    } else if rest.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("XLIST ")) {
        rest[6..].trim_start()
    } else {
        return None;
    };
    let after_open = after_verb.strip_prefix('(')?;
    let close = after_open.find(')')?;
    let flags = after_open[..close].to_ascii_lowercase();
    let mut tail = after_open[close + 1..].trim_start();
    // Skip hierarchy delimiter (`"/"`, `"."`, or `NIL`).
    if let Some(after_q) = tail.strip_prefix('"') {
        let mut chars = after_q.char_indices();
        let mut end = None;
        while let Some((idx, ch)) = chars.next() {
            if ch == '\\' {
                let _ = chars.next();
            } else if ch == '"' {
                end = Some(idx);
                break;
            }
        }
        tail = after_q.get(end? + 1..)?.trim_start();
    } else if tail.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("NIL")) {
        tail = tail[3..].trim_start();
    } else {
        let sp = tail.find(' ')?;
        tail = tail[sp..].trim_start();
    }
    let tail = tail.trim();
    if tail.is_empty() {
        return None;
    }
    let name = if trailing_literal_len(tail).is_some() {
        String::from_utf8_lossy(literal?).trim().to_string()
    } else if let Some(inner) = tail.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        inner.replace("\\\"", "\"").replace("\\\\", "\\")
    } else {
        tail.to_string()
    };
    if name.is_empty() {
        return None;
    }
    Some((flags, name))
}

fn build_folder_map(entries: Vec<(String, String)>) -> FolderMap {
    let mut map = FolderMap { inbox: "INBOX".into(), ..Default::default() };

    // Pass 1: authoritative RFC 6154 SPECIAL-USE flags (and Gmail XLIST equivalents).
    let mut all_mail: Option<String> = None;
    for (flags, name) in &entries {
        if name.eq_ignore_ascii_case("INBOX") {
            map.inbox = name.clone();
        }
        let has_flag = |f: &str| flags.split_whitespace().any(|tok| tok == f);
        if map.sent.is_none() && has_flag("\\sent") {
            map.sent = Some(name.clone());
        }
        if map.trash.is_none() && has_flag("\\trash") {
            map.trash = Some(name.clone());
        }
        if map.archive.is_none() && has_flag("\\archive") {
            map.archive = Some(name.clone());
        }
        if map.starred.is_none() && (has_flag("\\flagged") || has_flag("\\starred")) {
            map.starred = Some(name.clone());
        }
        if all_mail.is_none() && (has_flag("\\all") || has_flag("\\allmail")) {
            all_mail = Some(name.clone());
        }
    }

    // Pass 2: well-known mailbox name fallbacks across English, Spanish, French, German, Portuguese, etc.
    let find_name = |candidates: &[&str]| -> Option<String> {
        for cand in candidates {
            if let Some((_, n)) = entries.iter().find(|(_, n)| n.eq_ignore_ascii_case(cand)) {
                return Some(n.clone());
            }
        }
        for cand in candidates {
            if let Some((_, n)) = entries.iter().find(|(_, n)| {
                let leaf = n.rsplit(['/', '.']).next().unwrap_or(n);
                leaf.eq_ignore_ascii_case(cand)
            }) {
                return Some(n.clone());
            }
        }
        None
    };

    if map.sent.is_none() {
        map.sent = find_name(&[
            "[Gmail]/Sent Mail",
            "[Gmail]/Enviados",
            "[Gmail]/Gesendet",
            "[Gmail]/Messages envoy&AOk-s",
            "[Gmail]/Messages envoyés",
            "[Gmail]/E-mails enviados",
            "Sent Items",
            "Sent Messages",
            "Sent Mail",
            "Sent",
            "Enviados",
            "Elementos enviados",
        ]);
    }
    if map.trash.is_none() {
        map.trash = find_name(&[
            "[Gmail]/Trash",
            "[Gmail]/Bin",
            "[Gmail]/Papelera",
            "[Gmail]/Papierkorb",
            "[Gmail]/Corbeille",
            "[Gmail]/Lixeira",
            "Deleted Items",
            "Deleted Messages",
            "Elementos eliminados",
            "Trash",
            "Bin",
            "Papelera",
        ]);
    }
    if map.archive.is_none() {
        map.archive = find_name(&[
            "Archive",
            "Archivo",
            "Archiv",
            "Archives",
            "[Gmail]/All Mail",
            "[Gmail]/Todos",
            "[Gmail]/Alle Nachrichten",
            "[Gmail]/Tous les messages",
            "All Mail",
            "Todos",
        ])
        .or(all_mail);
    }
    if map.starred.is_none() {
        map.starred = find_name(&[
            "[Gmail]/Starred",
            "[Gmail]/Destacados",
            "[Gmail]/Markiert",
            "[Gmail]/Suivis",
            "[Gmail]/Com estrela",
            "Starred",
            "Flagged",
            "Destacados",
        ]);
    }
    map
}

fn parse_list_items(items: &[ImapItem]) -> FolderMap {
    let mut entries = Vec::new();
    for item in items {
        if let Some((flags, name)) = parse_list_line(&item.line, item.literals.first().map(|v| v.as_slice())) {
            if !flags.contains("\\noselect") {
                entries.push((flags, name));
            }
        }
    }
    build_folder_map(entries)
}

/// Discover `Inbox`, `Starred`, `Sent`, `Archive`, and `Trash` mailboxes from IMAP `LIST "" "*"`
/// lines using RFC 6154 `SPECIAL-USE` attributes first and provider-name fallbacks second.
pub fn parse_list_folders<S: AsRef<str>>(lines: &[S]) -> FolderMap {
    let mut entries = Vec::new();
    for raw in lines {
        if let Some((flags, name)) = parse_list_line(raw.as_ref(), None) {
            if !flags.contains("\\noselect") {
                entries.push((flags, name));
            }
        }
    }
    build_folder_map(entries)
}

fn imap_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        if ch == '\\' || ch == '"' {
            out.push('\\');
        }
        if !matches!(ch, '\r' | '\n') {
            out.push(ch);
        }
    }
    out.push('"');
    out
}

fn trailing_literal_len(line: &str) -> Option<usize> {
    let s = line.trim_end();
    if !s.ends_with('}') {
        return None;
    }
    let open = s.rfind('{')?;
    let inside = &s[open + 1..s.len() - 1];
    let digits = inside.strip_suffix('+').unwrap_or(inside);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

#[cfg(test)]
fn parse_fetch_item(item: &ImapItem) -> Option<Message> {
    parse_fetch_item_for(item, MailFolder::Inbox, "")
}

fn parse_fetch_item_for(item: &ImapItem, folder: MailFolder, own_email: &str) -> Option<Message> {
    if !item.line.starts_with("* ") || !item.line.to_ascii_uppercase().contains(" FETCH ") {
        return None;
    }
    let uid = extract_u32_field(&item.line, "UID ")?;
    let flags = extract_paren_field(&item.line, "FLAGS ").unwrap_or_default();
    let flags_low = flags.to_ascii_lowercase();
    let seen = flags_low.contains("\\seen");
    let starred = flags_low.contains("\\flagged");
    let internal_date = extract_quoted_field(&item.line, "INTERNALDATE ").unwrap_or_default();

    // Determine which literal is headers vs body snippet (servers may return fields in either order,
    // and an empty `BODY[TEXT]<0> ""` consumes 0 literals!).
    let upper = item.line.to_ascii_uppercase();
    let header_pos = upper.find("HEADER.FIELDS");
    let text_pos = upper.find("BODY[TEXT]");
    let (hdr_bytes, body_bytes) = match (header_pos, text_pos) {
        (Some(h), Some(t)) if t < h && item.literals.len() >= 2 => {
            (item.literals.get(1).map(|v| v.as_slice()), item.literals.first().map(|v| v.as_slice()))
        }
        _ => (item.literals.first().map(|v| v.as_slice()), item.literals.get(1).map(|v| v.as_slice())),
    };

    let headers = hdr_bytes.map(|b| parse_headers(&String::from_utf8_lossy(b))).unwrap_or_default();
    let raw_from = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("from")).map(|(_, v)| v.as_str()).unwrap_or("");
    let raw_to = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("to")).map(|(_, v)| v.as_str()).unwrap_or("");
    let raw_subject = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("subject")).map(|(_, v)| v.as_str()).unwrap_or("");
    let raw_date = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("date")).map(|(_, v)| v.as_str()).unwrap_or("");

    let (mut from_name, mut from_email) = parse_from(&decode_rfc2047(raw_from));
    // In Sent mail, show the recipient (`To: <name>`) when the sender is the user's own account.
    if folder == MailFolder::Sent && !raw_to.is_empty() && (own_email.is_empty() || from_email.eq_ignore_ascii_case(own_email)) {
        let first_to = raw_to.split(',').next().unwrap_or(raw_to);
        let (to_name, to_email) = parse_from(&decode_rfc2047(first_to));
        if !to_name.is_empty() && to_name != "Unknown" {
            from_name = format!("To: {to_name}");
            from_email = to_email;
        }
    }
    let subject = {
        let s = decode_rfc2047(raw_subject).trim().to_string();
        if s.is_empty() { "(No subject)".to_string() } else { s }
    };
    let snippet = body_bytes.map(|b| extract_readable_text(b, 140)).unwrap_or_default();
    let at = parse_imap_date(&internal_date).or_else(|| parse_rfc2822_date(raw_date)).unwrap_or_else(crate::util::now);

    Some(Message {
        account: String::new(),
        uid,
        from_name,
        from_email,
        subject,
        snippet,
        at,
        unread: !seen,
        starred,
        folder,
    })
}

fn extract_u32_field(line: &str, key: &str) -> Option<u32> {
    let upper = line.to_ascii_uppercase();
    let idx = upper.find(key)? + key.len();
    let rest = line[idx..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn extract_paren_field(line: &str, key: &str) -> Option<String> {
    let upper = line.to_ascii_uppercase();
    let idx = upper.find(key)? + key.len();
    let rest = line[idx..].trim_start();
    let after = rest.strip_prefix('(')?;
    let end = after.find(')')?;
    Some(after[..end].to_string())
}

fn extract_quoted_field(line: &str, key: &str) -> Option<String> {
    let upper = line.to_ascii_uppercase();
    let idx = upper.find(key)? + key.len();
    let rest = line[idx..].trim_start();
    let after = rest.strip_prefix('"')?;
    let end = after.find('"')?;
    Some(after[..end].to_string())
}

fn parse_headers(raw: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in raw.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            break;
        }
        if line.starts_with([' ', '\t']) {
            if let Some((_, val)) = out.last_mut() {
                val.push(' ');
                val.push_str(line.trim());
            }
        } else if let Some((k, v)) = line.split_once(':') {
            out.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    out
}

fn parse_from(raw: &str) -> (String, String) {
    let raw = raw.trim();
    if let (Some(lt), Some(gt)) = (raw.rfind('<'), raw.rfind('>')) {
        if lt < gt {
            let email = raw[lt + 1..gt].trim().to_string();
            let name = raw[..lt].trim().trim_matches('"').trim().to_string();
            let display = if name.is_empty() { email.split('@').next().unwrap_or(&email).to_string() } else { name };
            return (display, email);
        }
    }
    let email = raw.trim_matches('"').trim().to_string();
    let display = email.split('@').next().unwrap_or(&email).to_string();
    (if display.is_empty() { "Unknown".into() } else { display }, email)
}

/// Decode RFC 2047 encoded words (`=?UTF-8?B?...?=` and `=?UTF-8?Q?...?=`).
pub fn decode_rfc2047(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("=?") {
        let before = &rest[..start];
        // RFC 2047: ignore pure linear whitespace between adjacent encoded words.
        if !(before.chars().all(|c| c.is_ascii_whitespace()) && !out.is_empty() && rest[start..].starts_with("=?")) {
            out.push_str(before);
        }
        let after = &rest[start + 2..];
        let Some(q1) = after.find('?') else {
            out.push_str("=?");
            rest = after;
            continue;
        };
        let charset = &after[..q1];
        let after_q1 = &after[q1 + 1..];
        let Some(q2) = after_q1.find('?') else {
            out.push_str("=?");
            rest = after;
            continue;
        };
        let enc = &after_q1[..q2];
        let after_q2 = &after_q1[q2 + 1..];
        let Some(end) = after_q2.find("?=") else {
            out.push_str("=?");
            rest = after;
            continue;
        };
        let payload = &after_q2[..end];
        let bytes = if enc.eq_ignore_ascii_case("B") {
            decode_base64(payload)
        } else if enc.eq_ignore_ascii_case("Q") {
            decode_q_word(payload)
        } else {
            payload.as_bytes().to_vec()
        };
        if charset.eq_ignore_ascii_case("iso-8859-1") || charset.eq_ignore_ascii_case("windows-1252") || charset.eq_ignore_ascii_case("latin1") {
            out.extend(bytes.into_iter().map(|b| b as char));
        } else {
            out.push_str(&String::from_utf8_lossy(&bytes));
        }
        rest = &after_q2[end + 2..];
    }
    out.push_str(rest);
    out
}

fn decode_q_word(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'_' => {
                out.push(b' ');
                i += 1;
            }
            b'=' if i + 2 < b.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(b[i + 1]), hex_val(b[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'=');
                    i += 1;
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

fn decode_qp(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'=' {
            if i + 2 < b.len() && b[i + 1] == b'\r' && b[i + 2] == b'\n' {
                i += 3;
                continue;
            }
            if i + 1 < b.len() && b[i + 1] == b'\n' {
                i += 2;
                continue;
            }
            if i + 2 < b.len() {
                if let (Some(hi), Some(lo)) = (hex_val(b[i + 1]), hex_val(b[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_base64(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in s.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        };
        buf = (buf << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    out
}

/// Extract clean human-readable preview text from raw MIME/HTML/quoted-printable body bytes.
pub fn extract_readable_text(raw: &[u8], max_chars: usize) -> String {
    let text = String::from_utf8_lossy(raw);
    let mut lines = Vec::new();
    let mut in_mime_headers = false;
    let mut is_base64_part = false;
    let mut is_qp = text.contains("=20") || text.contains("=\r\n") || text.contains("=\n");

    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.starts_with("--") && trimmed.len() >= 8 && !trimmed.contains(' ') {
            in_mime_headers = true;
            is_base64_part = false;
            continue;
        }
        if in_mime_headers {
            if trimmed.is_empty() {
                in_mime_headers = false;
            } else {
                let low = trimmed.to_ascii_lowercase();
                if low.contains("content-transfer-encoding:") && low.contains("base64") {
                    is_base64_part = true;
                } else if low.contains("content-transfer-encoding:") && low.contains("quoted-printable") {
                    is_qp = true;
                }
            }
            continue;
        }
        if is_base64_part {
            continue;
        }
        lines.push(line);
    }

    let joined = lines.join("\n");
    let decoded = if is_qp { decode_qp(&joined) } else { joined };
    let stripped = strip_html(&decoded);
    let mut clean = String::with_capacity(stripped.len().min(max_chars + 4));
    let mut last_space = true;
    for ch in stripped.chars() {
        if ch.is_whitespace() {
            if !last_space {
                clean.push(' ');
                last_space = true;
            }
        } else if !ch.is_control() {
            clean.push(ch);
            last_space = false;
        }
        if clean.chars().count() >= max_chars {
            break;
        }
    }
    clean.trim().to_string()
}

fn strip_html(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut in_tag = false;
    let mut skip_block: Option<&[u8]> = None;
    while i < bytes.len() {
        if let Some(end_tag) = skip_block {
            if bytes[i..].len() >= end_tag.len() && bytes[i..i + end_tag.len()].eq_ignore_ascii_case(end_tag) {
                i += end_tag.len();
                skip_block = None;
            } else {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'<' {
            let rem = &bytes[i..];
            if rem.len() >= 6 && rem[..6].eq_ignore_ascii_case(b"<style") {
                skip_block = Some(b"</style>");
                i += 6;
                continue;
            }
            if rem.len() >= 7 && rem[..7].eq_ignore_ascii_case(b"<script") {
                skip_block = Some(b"</script>");
                i += 7;
                continue;
            }
            if rem.len() >= 5 && rem[..5].eq_ignore_ascii_case(b"<head") {
                skip_block = Some(b"</head>");
                i += 5;
                continue;
            }
            in_tag = true;
            out.push(' ');
            i += 1;
            continue;
        }
        if bytes[i] == b'>' && in_tag {
            in_tag = false;
            i += 1;
            continue;
        }
        if !in_tag {
            if let Some(ch) = s.get(i..).and_then(|t| t.chars().next()) {
                out.push(ch);
                i += ch.len_utf8();
            } else {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

fn month_num(m: &str) -> Option<i64> {
    match m.to_ascii_lowercase().as_str() {
        "jan" => Some(1),
        "feb" => Some(2),
        "mar" => Some(3),
        "apr" => Some(4),
        "may" => Some(5),
        "jun" => Some(6),
        "jul" => Some(7),
        "aug" => Some(8),
        "sep" => Some(9),
        "oct" => Some(10),
        "nov" => Some(11),
        "dec" => Some(12),
        _ => None,
    }
}

/// Howard Hinnant's civil-to-days algorithm -> Unix timestamp (UTC seconds).
fn unix_from_ymdhms(year: i64, month: i64, day: i64, h: i64, m: i64, s: i64, tz_secs: i64) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    days * 86_400 + h * 3600 + m * 60 + s - tz_secs
}

fn parse_tz(s: &str) -> i64 {
    let b = s.as_bytes();
    if b.len() == 5 && matches!(b[0], b'+' | b'-') {
        if let (Ok(hh), Ok(mm)) = (s[1..3].parse::<i64>(), s[3..5].parse::<i64>()) {
            let sign = if b[0] == b'-' { -1 } else { 1 };
            return sign * (hh * 3600 + mm * 60);
        }
    }
    0
}

/// Parse IMAP `INTERNALDATE` such as `28-Dec-2026 11:42:05 +0000`.
pub fn parse_imap_date(s: &str) -> Option<i64> {
    let mut parts = s.split_whitespace();
    let date = parts.next()?;
    let time = parts.next()?;
    let tz = parts.next().unwrap_or("+0000");
    let mut d = date.split('-');
    let day: i64 = d.next()?.parse().ok()?;
    let month = month_num(d.next()?)?;
    let year: i64 = d.next()?.parse().ok()?;
    let mut t = time.split(':');
    let hh: i64 = t.next()?.parse().ok()?;
    let mm: i64 = t.next()?.parse().ok()?;
    let ss: i64 = t.next().unwrap_or("0").parse().ok()?;
    Some(unix_from_ymdhms(year, month, day, hh, mm, ss, parse_tz(tz)))
}

/// Parse RFC 2822 `Date:` such as `Mon, 28 Dec 2026 11:42:05 -0500`.
pub fn parse_rfc2822_date(s: &str) -> Option<i64> {
    let after = s.split_once(',').map_or(s, |(_, r)| r).trim();
    let parts: Vec<&str> = after.split_whitespace().collect();
    if parts.len() < 4 {
        return None;
    }
    let day: i64 = parts[0].parse().ok()?;
    let month = month_num(parts[1])?;
    let year: i64 = parts[2].parse().ok()?;
    let mut t = parts[3].split(':');
    let hh: i64 = t.next()?.parse().ok()?;
    let mm: i64 = t.next()?.parse().ok()?;
    let ss: i64 = t.next().unwrap_or("0").parse().ok()?;
    let tz = parts.get(4).copied().unwrap_or("+0000");
    Some(unix_from_ymdhms(year, month, day, hh, mm, ss, parse_tz(tz)))
}

// ---------------------------------------------------------------------------
// Public sync & async entry points (zero idle threads / RAM).
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Instant 0 ms local disk header cache (`%LOCALAPPDATA%\Lumo\mail_cache.json`,
// capped at 120 messages / < 80 KB so Mail opens instantaneously!).
// ---------------------------------------------------------------------------

const MAIL_CACHE_MAX_MSGS: usize = 120;
const MAIL_CACHE_MAX_BYTES: usize = 80 * 1024;

fn folder_tag(f: MailFolder) -> &'static str {
    match f {
        MailFolder::Inbox => "inbox",
        MailFolder::Starred => "starred",
        MailFolder::Sent => "sent",
        MailFolder::Archive => "archive",
        MailFolder::Trash => "trash",
    }
}

fn folder_from_tag(s: &str) -> MailFolder {
    match s {
        "starred" => MailFolder::Starred,
        "sent" => MailFolder::Sent,
        "archive" => MailFolder::Archive,
        "trash" => MailFolder::Trash,
        _ => MailFolder::Inbox,
    }
}

fn mail_cache_path() -> std::path::PathBuf {
    crate::util::data_dir().join("mail_cache.json")
}

fn mail_cache_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn json_esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_unesc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some(o) => out.push(o),
                None => break,
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn serialize_cache(msgs: &[Message]) -> String {
    let mut out = String::from("[\n");
    for (count, m) in msgs.iter().take(MAIL_CACHE_MAX_MSGS).enumerate() {
        let entry = format!(
            "  {{\"a\":{},\"u\":{},\"fn\":{},\"fe\":{},\"s\":{},\"sn\":{},\"t\":{},\"ur\":{},\"st\":{},\"f\":{}}}",
            json_esc(&m.account),
            m.uid,
            json_esc(&m.from_name),
            json_esc(&m.from_email),
            json_esc(&m.subject),
            json_esc(&m.snippet),
            m.at,
            m.unread,
            m.starred,
            json_esc(folder_tag(m.folder)),
        );
        if out.len() + entry.len() + 4 > MAIL_CACHE_MAX_BYTES {
            break;
        }
        if count > 0 {
            out.push_str(",\n");
        }
        out.push_str(&entry);
    }
    out.push_str("\n]\n");
    out
}

fn parse_cache(raw: &str) -> Vec<Message> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let l = line.trim().trim_end_matches(',');
        if !l.starts_with('{') || !l.ends_with('}') {
            continue;
        }
        let get_str = |key: &str| -> String {
            let pat = format!("\"{key}\":\"");
            let Some(start) = l.find(&pat) else { return String::new() };
            let rest = &l[start + pat.len()..];
            let mut esc = false;
            for (idx, ch) in rest.char_indices() {
                if esc {
                    esc = false;
                } else if ch == '\\' {
                    esc = true;
                } else if ch == '"' {
                    return json_unesc(&rest[..idx]);
                }
            }
            String::new()
        };
        let get_tok = |key: &str| -> &str {
            let pat = format!("\"{key}\":");
            let Some(start) = l.find(&pat) else { return "" };
            let rest = &l[start + pat.len()..];
            let end = rest.find([',', '}']).unwrap_or(rest.len());
            rest[..end].trim()
        };
        let uid: u32 = get_tok("u").parse().unwrap_or(0);
        if uid == 0 {
            continue;
        }
        out.push(Message {
            account: get_str("a"),
            uid,
            from_name: get_str("fn"),
            from_email: get_str("fe"),
            subject: get_str("s"),
            snippet: get_str("sn"),
            at: get_tok("t").parse().unwrap_or(0),
            unread: get_tok("ur") == "true",
            starred: get_tok("st") == "true",
            folder: folder_from_tag(&get_str("f")),
        });
    }
    out
}

/// Deterministic IMAP command plan for deleting UIDs from `folder`, decoupled from TLS I/O so
/// Gmail Trash moves, RFC 3501 COPY+STORE+EXPUNGE fallbacks, Starred unflagging, and permanent
/// Trash expunges are directly unit-tested.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DeletePlan {
    /// When deleting from virtual/real Starred, clear `\Flagged` first so Gmail's `[Gmail]/Starred`
    /// never keeps a phantom starred reference alongside Trash.
    pre_clear_flag: Option<String>,
    /// RFC 6851 `UID MOVE` to Trash when `MOVE` capability is advertised and `folder != Trash`.
    move_cmd: Option<String>,
    /// Ordered RFC 3501 commands (`UID COPY` to Trash if non-permanent + `UID STORE +FLAGS.SILENT (\Deleted)`).
    fallback_cmds: Vec<String>,
    /// `UID EXPUNGE <set>` (RFC 4315 UIDPLUS) when available, else `EXPUNGE`.
    expunge_cmd: Option<String>,
}

fn build_delete_commands(
    uid_set: &str,
    folder: MailFolder,
    trash_mailbox: Option<&str>,
    has_move: bool,
    has_uidplus: bool,
) -> DeletePlan {
    let pre_clear_flag = (folder == MailFolder::Starred)
        .then(|| format!("UID STORE {uid_set} -FLAGS.SILENT (\\Flagged)"));
    let expunge = if has_uidplus {
        format!("UID EXPUNGE {uid_set}")
    } else {
        "EXPUNGE".to_string()
    };
    if folder != MailFolder::Trash {
        if let Some(trash) = trash_mailbox.filter(|t| !t.trim().is_empty()) {
            let quoted = imap_quote(trash);
            if has_move {
                return DeletePlan {
                    pre_clear_flag,
                    move_cmd: Some(format!("UID MOVE {uid_set} {quoted}")),
                    fallback_cmds: Vec::new(),
                    expunge_cmd: None,
                };
            }
            return DeletePlan {
                pre_clear_flag,
                move_cmd: None,
                fallback_cmds: vec![
                    format!("UID COPY {uid_set} {quoted}"),
                    format!("UID STORE {uid_set} +FLAGS.SILENT (\\Deleted)"),
                ],
                expunge_cmd: Some(expunge),
            };
        }
    }
    DeletePlan {
        pre_clear_flag,
        move_cmd: None,
        fallback_cmds: vec![format!("UID STORE {uid_set} +FLAGS.SILENT (\\Deleted)")],
        expunge_cmd: Some(expunge),
    }
}

/// Immediately prune deleted UIDs from the local `mail_cache.json` disk cache (for `folder`, and
/// also across Inbox/Starred when deleting from either, since Starred aliases Inbox UIDs on many
/// servers) so reopening Mail or switching folders can NEVER reload deleted messages from disk!
fn remove_cached_uids_at(path: &std::path::Path, account: &str, folder: MailFolder, uids: &[u32]) {
    if uids.is_empty() {
        return;
    }
    let _guard = mail_cache_lock().lock().ok();
    let Ok(raw) = std::fs::read_to_string(path) else { return };
    let mut all = parse_cache(&raw);
    let before = all.len();
    let acct_low = account.trim().to_ascii_lowercase();
    all.retain(|m| {
        if !uids.contains(&m.uid) {
            return true;
        }
        let acct_match = acct_low.is_empty() || m.account.eq_ignore_ascii_case(&acct_low);
        if !acct_match {
            return true;
        }
        // Always remove from the target folder; also prune cross-referenced Inbox/Starred copies.
        let folder_match = m.folder == folder
            || (folder == MailFolder::Inbox && m.folder == MailFolder::Starred)
            || (folder == MailFolder::Starred && m.folder == MailFolder::Inbox);
        !folder_match
    });
    if all.len() != before {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, serialize_cache(&all));
    }
}

/// Public helper to immediately prune deleted UIDs from `%LOCALAPPDATA%\Lumo\mail_cache.json`.
pub fn remove_cached_uids(account: &str, folder: MailFolder, uids: &[u32]) {
    remove_cached_uids_at(&mail_cache_path(), account, folder, uids);
}

fn save_cached_folder_at(path: &std::path::Path, account: &str, folder: MailFolder, msgs: &[Message]) {
    let _guard = mail_cache_lock().lock().ok();
    let mut all = std::fs::read_to_string(path).map(|s| parse_cache(&s)).unwrap_or_default();
    let acct_low = account.trim().to_ascii_lowercase();
    all.retain(|m| !(m.folder == folder && (acct_low.is_empty() || m.account.eq_ignore_ascii_case(&acct_low))));
    all.extend(msgs.iter().take(40).cloned());
    all.sort_by_key(|m| (std::cmp::Reverse(m.at), std::cmp::Reverse(m.uid)));
    all.truncate(MAIL_CACHE_MAX_MSGS);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, serialize_cache(&all));
}

fn load_cached_folder_at(path: &std::path::Path, account: &str, folder: MailFolder) -> Vec<Message> {
    let _guard = mail_cache_lock().lock().ok();
    let Ok(raw) = std::fs::read_to_string(path) else { return vec![] };
    let acct_low = account.trim().to_ascii_lowercase();
    let mut out: Vec<Message> = parse_cache(&raw)
        .into_iter()
        .filter(|m| m.folder == folder && (acct_low.is_empty() || m.account.eq_ignore_ascii_case(&acct_low)))
        .collect();
    out.sort_by_key(|m| (std::cmp::Reverse(m.at), std::cmp::Reverse(m.uid)));
    out
}

/// Instantly load cached headers for `(account, folder)` (`0 ms`, zero network).
/// Pass `""` for `account` to load cached messages across all connected accounts for `folder`.
pub fn load_cached_folder(account: &str, folder: MailFolder) -> Vec<Message> {
    load_cached_folder_at(&mail_cache_path(), account, folder)
}

/// Synchronously connect, authenticate, and fetch up to `max` newest INBOX messages.
pub fn sync(account: &Account, password: &str, max: usize) -> std::result::Result<(Vec<Message>, u32), String> {
    sync_folder(account, password, MailFolder::Inbox, max)
}

/// Synchronously connect (reusing warm persistent TLS/IMAP session when available) and fetch up
/// to `max` newest messages in `folder` using direct read-write `SELECT` (zero double round-trip)
/// and incremental cached-UID flag refresh!
pub fn sync_folder(account: &Account, password: &str, folder: MailFolder, max: usize) -> std::result::Result<(Vec<Message>, u32), String> {
    let acct = account.email.trim().to_string();
    let cached = load_cached_folder(&acct, folder);
    let result = with_session(account, password, |sess| {
        let (mut messages, total) = match folder {
            MailFolder::Inbox => {
                // Direct read-write SELECT eliminates the EXAMINE -> SELECT double round-trip on first click/star/delete!
                let total = sess.select("INBOX", false, true)?;
                let msgs = sess.imap.fetch_recent(total, max, MailFolder::Inbox, &acct, &cached)?;
                (msgs, total)
            }
            MailFolder::Starred => {
                let map = cached_or_discover_folders(&mut sess.imap, account);
                let mut loaded = None;
                if let Some(mb) = map.mailbox_for(MailFolder::Starred) {
                    if let Ok(total) = sess.select(mb, false, true) {
                        if let Ok(mut msgs) = sess.imap.fetch_recent(total, max, MailFolder::Starred, &acct, &cached) {
                            for m in &mut msgs {
                                m.starred = true;
                            }
                            loaded = Some((msgs, total));
                        }
                    }
                }
                if let Some(pair) = loaded {
                    pair
                } else {
                    let _ = sess.select("INBOX", false, true)?;
                    let uids = sess.imap.uid_search("FLAGGED")?;
                    let total = uids.len() as u32;
                    let mut msgs = sess.imap.fetch_by_uids(&uids, max, MailFolder::Starred, &acct)?;
                    for m in &mut msgs {
                        m.starred = true;
                    }
                    (msgs, total)
                }
            }
            MailFolder::Sent | MailFolder::Archive | MailFolder::Trash => {
                let map = cached_or_discover_folders(&mut sess.imap, account);
                if let Some(mb) = map.mailbox_for(folder) {
                    let total = sess.select(mb, false, true)?;
                    let msgs = sess.imap.fetch_recent(total, max, folder, &acct, &cached)?;
                    (msgs, total)
                } else {
                    (vec![], 0)
                }
            }
        };
        for m in &mut messages {
            m.account.clone_from(&acct);
        }
        Ok((messages, total))
    })?;
    save_cached_folder_at(&mail_cache_path(), &acct, folder, &result.0);
    Ok(result)
}

fn select_folder_rw(sess: &mut PooledSession, account: &Account, folder: MailFolder) -> std::result::Result<FolderMap, String> {
    let map = cached_or_discover_folders(&mut sess.imap, account);
    let target = match folder {
        MailFolder::Inbox => "INBOX".to_string(),
        MailFolder::Starred => map.mailbox_for(MailFolder::Starred).unwrap_or("INBOX").to_string(),
        _ => map
            .mailbox_for(folder)
            .ok_or_else(|| format!("Folder {} is not available on this server", folder.label()))?
            .to_string(),
    };
    let _ = sess.select(&target, false, false)?;
    Ok(map)
}

/// Synchronously mark message `uid` as read (`unread = false`) or unread (`unread = true`).
pub fn mark_seen(account: &Account, password: &str, uid: u32, unread: bool) -> std::result::Result<(), String> {
    mark_seen_in_folder(account, password, MailFolder::Inbox, &[uid], unread)
}

/// Synchronously mark one or more UIDs in `folder` as read (`unread = false`) or unread (`unread = true`).
pub fn mark_seen_in_folder(account: &Account, password: &str, folder: MailFolder, uids: &[u32], unread: bool) -> std::result::Result<(), String> {
    if uids.is_empty() {
        return Ok(());
    }
    with_session(account, password, |sess| {
        let _ = select_folder_rw(sess, account, folder)?;
        sess.imap.mark_seen_uids(uids, !unread)
    })
}

/// Synchronously mark EVERY unseen message in `folder` as read; returns the number marked.
pub fn mark_all_read_sync(account: &Account, password: &str, folder: MailFolder) -> std::result::Result<usize, String> {
    with_session(account, password, |sess| {
        let _ = select_folder_rw(sess, account, folder)?;
        let unseen = sess.imap.uid_search("UNSEEN")?;
        let count = unseen.len();
        if !unseen.is_empty() {
            sess.imap.mark_seen_uids(&unseen, true)?;
        }
        Ok(count)
    })
}

/// Synchronously toggle `\Flagged` (Star/Favorite) on `uid` in `folder`.
pub fn set_starred_sync(account: &Account, password: &str, folder: MailFolder, uid: u32, starred: bool) -> std::result::Result<(), String> {
    with_session(account, password, |sess| {
        let _ = select_folder_rw(sess, account, folder)?;
        sess.imap.set_flagged_uid(uid, starred)
    })
}

/// Synchronously delete (or move to Trash) one or more UIDs in `folder`.
/// If `folder == MailFolder::Trash`, messages are permanently expunged (`UID EXPUNGE` / `EXPUNGE`).
/// Prunes deleted UIDs from `mail_cache.json` immediately so they never resurrect from local cache.
pub fn delete_messages_sync(account: &Account, password: &str, folder: MailFolder, uids: &[u32]) -> std::result::Result<(), String> {
    if uids.is_empty() {
        return Ok(());
    }
    let acct = account.email.trim();
    remove_cached_uids(acct, folder, uids);
    with_session(account, password, |sess| {
        let mut map = cached_or_discover_folders(&mut sess.imap, account);
        // If Trash was not cached yet (e.g. cold cache before folder list), refresh discovery once.
        if folder != MailFolder::Trash && map.trash.is_none() {
            let fresh = sess.imap.list_folders();
            if fresh.trash.is_some() {
                map = fresh;
                if let Ok(mut guard) = folder_cache().lock() {
                    guard.insert(account_cache_key(account), map.clone());
                }
            }
        }
        let target = match folder {
            MailFolder::Inbox => "INBOX".to_string(),
            MailFolder::Starred => map.mailbox_for(MailFolder::Starred).unwrap_or("INBOX").to_string(),
            _ => map
                .mailbox_for(folder)
                .ok_or_else(|| format!("Folder {} is not available on this server", folder.label()))?
                .to_string(),
        };
        let _ = sess.select(&target, false, false)?;
        let res = sess.imap.delete_uids(uids, folder, map.trash.as_deref());
        // Force a fresh SELECT on next fetch so message sequence numbers stay exact after EXPUNGE/MOVE.
        sess.selected = None;
        res
    })
}

/// Synchronously fetch a readable plain-text body for message `uid`.
pub fn fetch_body(account: &Account, password: &str, uid: u32) -> std::result::Result<String, String> {
    fetch_body_in_folder(account, password, MailFolder::Inbox, uid)
}

/// Synchronously fetch a readable plain-text body for message `uid` in `folder`.
pub fn fetch_body_in_folder(account: &Account, password: &str, folder: MailFolder, uid: u32) -> std::result::Result<String, String> {
    with_session(account, password, |sess| {
        let _ = select_folder_rw(sess, account, folder)?;
        sess.imap.fetch_body(uid)
    })
}

/// Fetch messages for any `MailFolder` asynchronously (posts `Event::FolderSynced`).
pub fn fetch_folder(account: Account, folder: MailFolder, max: usize, post: Post<Event>) {
    crate::util::thread("mail-folder", move || {
        let Some(password) = load_password(&account.email) else {
            post(Event::Error("No saved credentials for this account".into()));
            return;
        };
        match sync_folder(&account, &password, folder, max) {
            Ok((messages, total)) => post(Event::FolderSynced { folder, messages, total }),
            Err(e) => post(Event::Error(e)),
        }
    });
}

/// Lightweight background Inbox poll for email notifications even while the Mail panel is closed.
/// Uses the shared per-account `NewMailTracker` so the first poll establishes a baseline (no startup
/// spam) and subsequent polls emit `Event::NewArrivals { messages }` ONLY for newly arrived unread
/// messages, while also posting `Event::Synced` to keep the unread counter fresh!
pub fn poll_new_mail_async(accounts: Vec<Account>, max_per_account: usize, post: Post<Event>) {
    static TRACKER: OnceLock<Mutex<NewMailTracker>> = OnceLock::new();
    if accounts.is_empty() {
        if let Ok(mut tr) = TRACKER.get_or_init(|| Mutex::new(NewMailTracker::new())).lock() {
            tr.reset();
        }
        return;
    }
    crate::util::thread("mail-bg-poll", move || {
        let mut all = Vec::new();
        let mut total = 0u32;
        let results: Vec<std::result::Result<(Vec<Message>, u32), String>> = std::thread::scope(|s| {
            let handles: Vec<_> = accounts
                .into_iter()
                .map(|account| {
                    s.spawn(move || {
                        let Some(password) = load_password(&account.email) else {
                            return Err(format!("No saved credentials for {}", account.email));
                        };
                        sync_folder(&account, &password, MailFolder::Inbox, max_per_account)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err("Mail poll worker panicked".into())))
                .collect()
        });
        let mut any_ok = false;
        for (msgs, cnt) in results.into_iter().flatten() {
            any_ok = true;
            total = total.saturating_add(cnt);
            all.extend(msgs);
        }
        if !any_ok {
            return;
        }
        all.sort_by_key(|m| (std::cmp::Reverse(m.at), std::cmp::Reverse(m.uid)));
        let newly_arrived = if let Ok(mut tr) = TRACKER.get_or_init(|| Mutex::new(NewMailTracker::new())).lock() {
            tr.ingest(&all)
        } else {
            Vec::new()
        };
        post(Event::Synced { messages: all, total_inbox: total });
        if !newly_arrived.is_empty() {
            post(Event::NewArrivals { messages: newly_arrived });
        }
    });
}

/// Fetch messages for `folder` across multiple connected accounts in parallel, merging newest-first.
pub fn fetch_folder_all(accounts: Vec<Account>, folder: MailFolder, max_per_account: usize, post: Post<Event>) {
    crate::util::thread("mail-folder-all", move || {
        let mut all = Vec::new();
        let mut total = 0u32;
        let mut last_err = None;
        let results: Vec<std::result::Result<(Vec<Message>, u32), String>> = std::thread::scope(|s| {
            let handles: Vec<_> = accounts
                .into_iter()
                .map(|account| {
                    s.spawn(move || {
                        let Some(password) = load_password(&account.email) else {
                            return Err(format!("No saved credentials for {}", account.email));
                        };
                        sync_folder(&account, &password, folder, max_per_account)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err("Mail sync worker panicked".into())))
                .collect()
        });
        for res in results {
            match res {
                Ok((msgs, cnt)) => {
                    total = total.saturating_add(cnt);
                    all.extend(msgs);
                }
                Err(e) => last_err = Some(e),
            }
        }
        if all.is_empty() {
            if let Some(e) = last_err {
                post(Event::Error(e));
                return;
            }
        }
        all.sort_by_key(|m| (std::cmp::Reverse(m.at), std::cmp::Reverse(m.uid)));
        post(Event::FolderSynced { folder, messages: all, total });
    });
}

/// Delete one or more messages asynchronously (moves to Trash; permanently deletes when already in Trash).
/// Prunes deleted UIDs from `mail_cache.json` immediately before hitting IMAP and always posts
/// `Event::Deleted { account, folder, uids, ok, err }` so the shell knows cleanly whether IMAP succeeded.
pub fn delete_messages(account: Account, folder: MailFolder, uids: Vec<u32>, post: Post<Event>) {
    let acct_email = account.email.trim().to_string();
    // Prune synchronously before spawning the worker so any immediate folder switch / reopen
    // reads the already-pruned disk cache at 0 ms.
    remove_cached_uids(&acct_email, folder, &uids);
    crate::util::thread("mail-delete", move || {
        let Some(password) = load_password(&account.email) else {
            post(Event::Deleted {
                account: acct_email,
                folder,
                uids,
                ok: false,
                err: Some("No saved credentials for this account".into()),
            });
            return;
        };
        match delete_messages_sync(&account, &password, folder, &uids) {
            Ok(()) => post(Event::Deleted {
                account: acct_email,
                folder,
                uids,
                ok: true,
                err: None,
            }),
            Err(e) => post(Event::Deleted {
                account: acct_email,
                folder,
                uids,
                ok: false,
                err: Some(e),
            }),
        }
    });
}

/// Toggle starred/favorite (`\Flagged`) on a message asynchronously.
pub fn set_starred(account: Account, folder: MailFolder, uid: u32, starred: bool, post: Post<Event>) {
    crate::util::thread("mail-star", move || {
        let Some(password) = load_password(&account.email) else {
            post(Event::Error("No saved credentials for this account".into()));
            return;
        };
        match set_starred_sync(&account, &password, folder, uid, starred) {
            Ok(()) => post(Event::Starred { folder, uid, starred }),
            Err(e) => post(Event::Error(e)),
        }
    });
}

/// Mark one or more messages in `folder` read (`read = true`) or unread (`read = false`) asynchronously.
pub fn mark_read(account: Account, folder: MailFolder, uids: Vec<u32>, read: bool, post: Post<Event>) {
    crate::util::thread("mail-mark-many", move || {
        let Some(password) = load_password(&account.email) else {
            post(Event::Error("No saved credentials for this account".into()));
            return;
        };
        let unread = !read;
        match mark_seen_in_folder(&account, &password, folder, &uids, unread) {
            Ok(()) => post(Event::MarkedMany { folder, uids, unread }),
            Err(e) => post(Event::Error(e)),
        }
    });
}

/// Mark all unread messages in `folder` as read asynchronously (`UID SEARCH UNSEEN` -> `+FLAGS.SILENT (\Seen)`).
pub fn mark_all_read(account: Account, folder: MailFolder, post: Post<Event>) {
    crate::util::thread("mail-mark-all", move || {
        let Some(password) = load_password(&account.email) else {
            post(Event::Error("No saved credentials for this account".into()));
            return;
        };
        match mark_all_read_sync(&account, &password, folder) {
            Ok(count) => post(Event::MarkedAllRead { folder, count }),
            Err(e) => post(Event::Error(e)),
        }
    });
}

/// Verify credentials against the IMAP server, persist password in Windows Credential Manager
/// only on success, and return the initial inbox snapshot asynchronously.
pub fn connect_and_save_async(account: Account, password: String, max: usize, post: Post<Event>) {
    crate::util::thread("mail-connect", move || {
        match sync(&account, &password, max) {
            Ok((messages, total_inbox)) => {
                if let Err(e) = save_password(&account.email, &password) {
                    post(Event::Error(e));
                } else {
                    post(Event::Synced { messages, total_inbox });
                }
            }
            Err(e) => post(Event::Error(e)),
        }
    });
}

/// Refresh INBOX asynchronously using credentials stored in Windows Credential Manager.
pub fn sync_async(account: Account, max: usize, post: Post<Event>) {
    crate::util::thread("mail-sync", move || {
        let Some(password) = load_password(&account.email) else {
            post(Event::Error("No saved credentials for this account".into()));
            return;
        };
        match sync(&account, &password, max) {
            Ok((messages, total_inbox)) => post(Event::Synced { messages, total_inbox }),
            Err(e) => post(Event::Error(e)),
        }
    });
}

/// Refresh INBOX asynchronously across one or more connected accounts in parallel, merging newest-first.
pub fn sync_all_async(accounts: Vec<Account>, max_per_account: usize, post: Post<Event>) {
    crate::util::thread("mail-sync-all", move || {
        let mut all = Vec::new();
        let mut total_inbox = 0u32;
        let mut last_err = None;
        let results: Vec<std::result::Result<(Vec<Message>, u32), String>> = std::thread::scope(|s| {
            let handles: Vec<_> = accounts
                .into_iter()
                .map(|account| {
                    s.spawn(move || {
                        let Some(password) = load_password(&account.email) else {
                            return Err(format!("No saved credentials for {}", account.email));
                        };
                        sync(&account, &password, max_per_account)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err("Mail sync worker panicked".into())))
                .collect()
        });
        for res in results {
            match res {
                Ok((msgs, total)) => {
                    total_inbox = total_inbox.saturating_add(total);
                    all.extend(msgs);
                }
                Err(e) => last_err = Some(e),
            }
        }
        if all.is_empty() {
            if let Some(e) = last_err {
                post(Event::Error(e));
                return;
            }
        }
        all.sort_by_key(|m| (std::cmp::Reverse(m.at), std::cmp::Reverse(m.uid)));
        post(Event::Synced { messages: all, total_inbox });
    });
}

/// Mark a message read/unread asynchronously using Windows Credential Manager credentials.
pub fn mark_read_async(account: Account, uid: u32, unread: bool, post: Post<Event>) {
    crate::util::thread("mail-mark", move || {
        let Some(password) = load_password(&account.email) else {
            post(Event::Error("No saved credentials for this account".into()));
            return;
        };
        match mark_seen(&account, &password, uid, unread) {
            Ok(()) => post(Event::Marked { uid, unread }),
            Err(e) => post(Event::Error(e)),
        }
    });
}

/// Max decoded inline/remote image side (px) and max images per open email to stay < 20 MB RAM.
pub const MAX_MAIL_IMAGE_PX: u32 = 720;
pub const MAX_MAIL_IMAGES: usize = 6;
const MAX_REMOTE_IMAGE_BYTES: usize = 2 * 1024 * 1024;

/// Split a raw MIME entity into `(header_pairs, body_bytes)`.
fn split_entity(raw: &[u8]) -> (Vec<(String, String)>, &[u8]) {
    if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
        let hdr = parse_headers(&String::from_utf8_lossy(&raw[..pos]));
        return (hdr, &raw[pos + 4..]);
    }
    if let Some(pos) = raw.windows(2).position(|w| w == b"\n\n") {
        let hdr = parse_headers(&String::from_utf8_lossy(&raw[..pos]));
        return (hdr, &raw[pos + 2..]);
    }
    (vec![], raw)
}

fn header_val<'a>(headers: &'a [(String, String)], name: &str) -> &'a str {
    headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).unwrap_or("")
}

fn header_param(header: &str, key: &str) -> Option<String> {
    let key_eq = format!("{}=", key.to_ascii_lowercase());
    for part in header.split(';').skip(1) {
        let trimmed = part.trim();
        let low = trimmed.to_ascii_lowercase();
        if low.starts_with(&key_eq) {
            let val = trimmed[key_eq.len()..].trim().trim_matches('"').trim_matches('\'');
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

fn decode_transfer(body: &[u8], encoding: &str) -> Vec<u8> {
    let enc = encoding.trim().to_ascii_lowercase();
    if enc.contains("base64") {
        decode_base64(&String::from_utf8_lossy(body))
    } else if enc.contains("quoted-printable") {
        decode_qp_bytes(body)
    } else {
        body.to_vec()
    }
}

fn decode_qp_bytes(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'=' {
            if i + 2 < b.len() && b[i + 1] == b'\r' && b[i + 2] == b'\n' {
                i += 3;
                continue;
            }
            if i + 1 < b.len() && b[i + 1] == b'\n' {
                i += 2;
                continue;
            }
            if i + 2 < b.len() {
                if let (Some(hi), Some(lo)) = (hex_val(b[i + 1]), hex_val(b[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

fn decode_charset(bytes: &[u8], charset: &str) -> String {
    let cs = charset.trim().to_ascii_lowercase();
    if cs == "iso-8859-1" || cs == "latin1" || cs == "latin-1" || cs == "windows-1252" || cs == "cp1252" {
        bytes.iter().map(|&b| b as char).collect()
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

#[derive(Default)]
struct MimeWalk {
    plain: Option<String>,
    html: Option<String>,
    inline_cids: HashMap<String, Pixels>,
    attachments: Vec<(String, usize)>,
}

fn walk_mime(raw: &[u8], depth: u8, out: &mut MimeWalk) {
    if depth == 0 {
        return;
    }
    let (headers, body) = split_entity(raw);
    let ct_raw = header_val(&headers, "content-type");
    let ct_main = ct_raw.split(';').next().unwrap_or("text/plain").trim().to_ascii_lowercase();
    let enc = header_val(&headers, "content-transfer-encoding");
    let disp = header_val(&headers, "content-disposition");
    let disp_low = disp.to_ascii_lowercase();
    let cid = header_val(&headers, "content-id").trim().trim_matches(['<', '>']).to_ascii_lowercase();

    if ct_main.starts_with("multipart/") {
        if let Some(boundary) = header_param(ct_raw, "boundary") {
            let marker = format!("--{boundary}");
            let marker_b = marker.as_bytes();
            let mut positions = Vec::new();
            let mut i = 0;
            while i + marker_b.len() <= body.len() {
                if &body[i..i + marker_b.len()] == marker_b {
                    positions.push(i);
                    i += marker_b.len();
                } else {
                    i += 1;
                }
            }
            for win in positions.windows(2) {
                let mut start = win[0] + marker_b.len();
                if body.get(start..start + 2) == Some(b"--") {
                    break;
                }
                if body.get(start) == Some(&b'\r') {
                    start += 1;
                }
                if body.get(start) == Some(&b'\n') {
                    start += 1;
                }
                let mut end = win[1];
                while end > start && matches!(body[end - 1], b'\r' | b'\n') {
                    end -= 1;
                }
                if start < end {
                    walk_mime(&body[start..end], depth - 1, out);
                }
            }
            return;
        }
    }

    let filename = header_param(disp, "filename").or_else(|| header_param(ct_raw, "name")).map(|s| decode_rfc2047(&s));
    let is_attachment = disp_low.starts_with("attachment");

    if ct_main.starts_with("image/") && !is_attachment && !cid.is_empty() && out.inline_cids.len() < MAX_MAIL_IMAGES {
        let decoded = decode_transfer(body, enc);
        if let Ok(px) = crate::image::decode(&decoded, MAX_MAIL_IMAGE_PX) {
            out.inline_cids.insert(cid, px);
        }
        return;
    }

    if is_attachment || (filename.is_some() && !ct_main.starts_with("text/")) {
        let name = filename.unwrap_or_else(|| "attachment".into());
        let decoded = decode_transfer(body, enc);
        out.attachments.push((name, decoded.len()));
        return;
    }

    let charset = header_param(ct_raw, "charset").unwrap_or_else(|| "utf-8".into());
    if ct_main == "text/html" && out.html.is_none() {
        let decoded = decode_transfer(body, enc);
        out.html = Some(decode_charset(&decoded, &charset));
    } else if (ct_main == "text/plain" || ct_main.is_empty()) && out.plain.is_none() {
        let decoded = decode_transfer(body, enc);
        out.plain = Some(decode_charset(&decoded, &charset));
    }
}

fn unescape_html_entities(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

fn html_attr(tag: &str, attr: &str) -> Option<String> {
    let low = tag.to_ascii_lowercase();
    let needle = format!("{attr}=");
    let mut pos = 0;
    while let Some(idx) = low[pos..].find(&needle) {
        let at = pos + idx;
        if at > 0 && tag.as_bytes()[at - 1].is_ascii_alphanumeric() {
            pos = at + needle.len();
            continue;
        }
        let rest = tag[at + needle.len()..].trim_start();
        if let Some(q) = rest.chars().next().filter(|&c| c == '"' || c == '\'') {
            let inner = &rest[1..];
            if let Some(end) = inner.find(q) {
                return Some(unescape_html_entities(inner[..end].trim()));
            }
        } else {
            let end = rest.find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/').unwrap_or(rest.len());
            return Some(unescape_html_entities(rest[..end].trim()));
        }
        pos = at + needle.len();
    }
    None
}

fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut space = true;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !space {
                out.push(' ');
                space = true;
            }
        } else if !ch.is_control() {
            out.push(ch);
            space = false;
        }
    }
    out.trim().to_string()
}

fn parse_html_to_blocks(html: &str, cids: &mut HashMap<String, Pixels>) -> (Vec<MailBlock>, Vec<MailLink>) {
    let mut blocks = Vec::new();
    let mut links: Vec<MailLink> = Vec::new();
    let mut buf = String::new();
    let mut in_heading = false;
    let mut cur_link_url: Option<String> = None;
    let mut cur_link_text = String::new();
    let mut img_count = 0usize;

    let flush = |blocks: &mut Vec<MailBlock>, buf: &mut String, heading: bool| {
        let clean = collapse_ws(&unescape_html_entities(buf));
        buf.clear();
        if !clean.is_empty() {
            if heading {
                blocks.push(MailBlock::Heading(clean));
            } else {
                blocks.push(MailBlock::Paragraph(clean));
            }
        }
    };

    let bytes = html.as_bytes();
    let mut i = 0;
    let mut skip_until: Option<&[u8]> = None;
    while i < bytes.len() {
        if let Some(end_tag) = skip_until {
            if bytes[i..].len() >= end_tag.len() && bytes[i..i + end_tag.len()].eq_ignore_ascii_case(end_tag) {
                i += end_tag.len();
                skip_until = None;
            } else {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'<' {
            let Some(rel_end) = bytes[i..].iter().position(|&b| b == b'>') else { break };
            let Some(tag) = html.get(i + 1..i + rel_end) else {
                i += rel_end + 1;
                continue;
            };
            let trimmed = tag.trim();
            let low = trimmed.to_ascii_lowercase();
            let name = low.trim_start_matches('/').split(|c: char| c.is_ascii_whitespace() || c == '/').next().unwrap_or("");
            let closing = low.starts_with('/');

            if !closing && matches!(name, "style" | "script" | "head" | "noscript") {
                skip_until = Some(match name {
                    "style" => b"</style>",
                    "script" => b"</script>",
                    "head" => b"</head>",
                    _ => b"</noscript>",
                });
                i += rel_end + 1;
                continue;
            }
            match name {
                "h1" | "h2" | "h3" | "h4" => {
                    flush(&mut blocks, &mut buf, in_heading);
                    in_heading = !closing;
                }
                "p" | "div" | "tr" | "li" | "blockquote" | "section" | "article" | "hr" => {
                    flush(&mut blocks, &mut buf, in_heading);
                    if !closing && name == "li" {
                        buf.push_str("• ");
                    }
                }
                "br" => {
                    flush(&mut blocks, &mut buf, in_heading);
                }
                "a" if !closing => {
                    if let Some(href) = html_attr(trimmed, "href") {
                        if href.starts_with("https://") || href.starts_with("http://") || href.starts_with("mailto:") {
                            cur_link_url = Some(href);
                            cur_link_text.clear();
                        }
                    }
                }
                "a" if closing => {
                    if let Some(url) = cur_link_url.take() {
                        let label = collapse_ws(&unescape_html_entities(&cur_link_text));
                        let label = if label.is_empty() { url.clone() } else { label };
                        if links.len() < 24 && !links.iter().any(|l| l.url == url) {
                            links.push(MailLink { label, url });
                        }
                    }
                    cur_link_text.clear();
                }
                "img" if !closing && img_count < MAX_MAIL_IMAGES => {
                    if let Some(src) = html_attr(trimmed, "src") {
                        let alt = html_attr(trimmed, "alt").unwrap_or_default();
                        let src_low = src.to_ascii_lowercase();
                        if let Some(cid_raw) = src_low.strip_prefix("cid:") {
                            let cid_key = cid_raw.trim().trim_matches(['<', '>']).to_string();
                            if let Some(pixels) = cids.remove(&cid_key) {
                                flush(&mut blocks, &mut buf, in_heading);
                                blocks.push(MailBlock::InlineImage { cid: cid_key, alt, pixels });
                                img_count += 1;
                            }
                        } else if src_low.starts_with("https://") && !src_low.contains("track") && !src_low.contains("pixel") && !src_low.contains("open.gif") {
                            // Ignore 1x1 tracking pixels when explicit dimensions are present.
                            let tiny = html_attr(trimmed, "width").is_some_and(|w| w == "1" || w == "0")
                                || html_attr(trimmed, "height").is_some_and(|h| h == "1" || h == "0");
                            if !tiny {
                                flush(&mut blocks, &mut buf, in_heading);
                                blocks.push(MailBlock::RemoteImage { url: src, alt });
                                img_count += 1;
                            }
                        }
                    }
                }
                _ => {}
            }
            i += rel_end + 1;
            continue;
        }
        if let Some(ch) = html.get(i..).and_then(|t| t.chars().next()) {
            buf.push(ch);
            if cur_link_url.is_some() {
                cur_link_text.push(ch);
            }
            i += ch.len_utf8();
        } else {
            i += 1;
        }
    }
    flush(&mut blocks, &mut buf, in_heading);
    (blocks, links)
}

fn extract_plain_links(text: &str) -> Vec<MailLink> {
    let mut out = Vec::new();
    for tok in text.split_whitespace() {
        let cleaned = tok.trim_matches(|c: char| matches!(c, '<' | '>' | '(' | ')' | '[' | ']' | ',' | '.' | ';' | '"' | '\''));
        if (cleaned.starts_with("https://") || cleaned.starts_with("http://")) && out.len() < 24 && !out.iter().any(|l: &MailLink| l.url == cleaned) {
            out.push(MailLink { label: cleaned.to_string(), url: cleaned.to_string() });
        }
    }
    out
}

/// Parse RFC 2369 `List-Unsubscribe` header returning `(https_url, mailto_uri)`.
pub fn parse_list_unsubscribe(raw: &str) -> (Option<String>, Option<String>) {
    let mut url: Option<String> = None;
    let mut mailto: Option<String> = None;
    let mut rest = raw;
    while let Some(lt) = rest.find('<') {
        let after = &rest[lt + 1..];
        let Some(gt) = after.find('>') else { break };
        let candidate = after[..gt].trim();
        let low = candidate.to_ascii_lowercase();
        if low.starts_with("https://") && url.is_none() {
            url = Some(candidate.to_string());
        } else if low.starts_with("mailto:") && mailto.is_none() {
            mailto = Some(candidate.to_string());
        }
        rest = &after[gt + 1..];
    }
    if url.is_none() && mailto.is_none() {
        let trimmed = raw.trim();
        let low = trimmed.to_ascii_lowercase();
        if low.starts_with("https://") {
            url = Some(trimmed.to_string());
        } else if low.starts_with("mailto:") {
            mailto = Some(trimmed.to_string());
        }
    }
    (url, mailto)
}

/// Parse a full RFC 5322 / MIME email into a structured `RichBody`.
pub fn parse_rich_mime(raw: &[u8]) -> RichBody {
    let (headers, _) = split_entity(raw);
    let (from_name, from_addr) = parse_from(&decode_rfc2047(header_val(&headers, "from")));
    let to = decode_rfc2047(header_val(&headers, "to")).trim().to_string();
    let cc = decode_rfc2047(header_val(&headers, "cc")).trim().to_string();
    let date = header_val(&headers, "date").trim().to_string();
    let message_id = header_val(&headers, "message-id").trim().to_string();
    let reply_to = {
        let raw_rt = decode_rfc2047(header_val(&headers, "reply-to"));
        if raw_rt.trim().is_empty() {
            String::new()
        } else {
            parse_from(&raw_rt).1
        }
    };
    let (list_unsubscribe_url, list_unsubscribe_mailto) = parse_list_unsubscribe(header_val(&headers, "list-unsubscribe"));
    let list_unsubscribe_post = header_val(&headers, "list-unsubscribe-post")
        .to_ascii_lowercase()
        .contains("list-unsubscribe=one-click");
    let subject = {
        let s = decode_rfc2047(header_val(&headers, "subject")).trim().to_string();
        if s.is_empty() { "(No subject)".to_string() } else { s }
    };

    let mut walk = MimeWalk::default();
    walk_mime(raw, 6, &mut walk);

    let (mut blocks, links) = if let Some(html) = walk.html.as_deref() {
        parse_html_to_blocks(html, &mut walk.inline_cids)
    } else if let Some(plain) = walk.plain.as_deref() {
        let paras: Vec<MailBlock> = plain
            .split("\n\n")
            .map(collapse_ws)
            .filter(|p| !p.is_empty())
            .map(MailBlock::Paragraph)
            .collect();
        let links = extract_plain_links(plain);
        (paras, links)
    } else {
        (vec![], vec![])
    };

    // Append any remaining inline CID images that weren't referenced by an `<img>` tag.
    for (cid, pixels) in walk.inline_cids {
        blocks.push(MailBlock::InlineImage { cid, alt: String::new(), pixels });
    }

    let text = blocks
        .iter()
        .filter_map(|b| match b {
            MailBlock::Heading(s) | MailBlock::Paragraph(s) => Some(s.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n\n");

    RichBody {
        from_name,
        from_addr,
        to,
        cc,
        date,
        subject,
        message_id,
        reply_to,
        list_unsubscribe_url,
        list_unsubscribe_mailto,
        list_unsubscribe_post,
        text,
        blocks,
        links,
        attachments: walk.attachments,
    }
}

/// Lazily fetch and decode a remote HTTPS email image (PNG/JPEG/GIF/WebP via WIC, downscaled to
/// `<= 720 px` and capped at 2 MB download so memory stays strictly < 20 MB).
pub fn fetch_mail_image(url: &str) -> std::result::Result<Pixels, String> {
    let bytes = crate::web::fetch(url, MAX_REMOTE_IMAGE_BYTES, |_| {}).map_err(|e| e.message())?;
    crate::image::decode(&bytes, MAX_MAIL_IMAGE_PX).map_err(|e| e.message())
}

/// Lazily fetch a remote email image off the UI thread and post `Event::RemoteImage`.
pub fn fetch_mail_image_async(uid: u32, url: String, post: Post<Event>) {
    crate::util::thread("mail-image", move || {
        if let Ok(pixels) = fetch_mail_image(&url) {
            post(Event::RemoteImage { uid, url, pixels });
        }
    });
}

/// Synchronously fetch full rich MIME body for message `uid` in `INBOX`.
pub fn fetch_rich(account: &Account, password: &str, uid: u32) -> std::result::Result<RichBody, String> {
    fetch_rich_in_folder(account, password, MailFolder::Inbox, uid)
}

/// Synchronously fetch full rich MIME body for message `uid` in `folder`.
pub fn fetch_rich_in_folder(account: &Account, password: &str, folder: MailFolder, uid: u32) -> std::result::Result<RichBody, String> {
    with_session(account, password, |sess| {
        let _ = select_folder_rw(sess, account, folder)?;
        sess.imap.fetch_rich(uid)
    })
}

/// Fetch full rich MIME body asynchronously from `INBOX` using Windows Credential Manager credentials.
pub fn fetch_rich_async(account: Account, uid: u32, post: Post<Event>) {
    fetch_rich_in_folder_async(account, MailFolder::Inbox, uid, post);
}

/// Fetch full rich MIME body asynchronously from any `MailFolder`.
pub fn fetch_rich_in_folder_async(account: Account, folder: MailFolder, uid: u32, post: Post<Event>) {
    crate::util::thread("mail-rich-body", move || {
        let Some(password) = load_password(&account.email) else {
            post(Event::Error("No saved credentials for this account".into()));
            return;
        };
        match fetch_rich_in_folder(&account, &password, folder, uid) {
            Ok(rich) => post(Event::RichBody { uid, rich }),
            Err(e) => post(Event::Error(e)),
        }
    });
}

/// Fetch full readable message body asynchronously using Windows Credential Manager credentials.
pub fn fetch_body_async(account: Account, uid: u32, post: Post<Event>) {
    crate::util::thread("mail-body", move || {
        let Some(password) = load_password(&account.email) else {
            post(Event::Error("No saved credentials for this account".into()));
            return;
        };
        match fetch_body(&account, &password, uid) {
            Ok(body) => post(Event::Body { uid, body }),
            Err(e) => post(Event::Error(e)),
        }
    });
}

// ---------------------------------------------------------------------------
// Native Schannel SMTP Client (Port 465 implicit TLS + Port 587 STARTTLS)
// ---------------------------------------------------------------------------

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn sanitize_header_value(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, '\r' | '\n' | '\0')).collect::<String>().trim().to_string()
}

fn encode_header_utf8(s: &str) -> String {
    let clean = sanitize_header_value(s);
    if clean.is_ascii() {
        clean
    } else {
        format!("=?UTF-8?B?{}?=", encode_base64(clean.as_bytes()))
    }
}

/// Build a clean RFC 5322 message (Reply or Forward) with optional `In-Reply-To`/`References`
/// and SMTP dot-stuffing. When `is_forward` is `true`, prefixes `Fwd: ` instead of `Re: `.
fn build_rfc5322_message(from: &str, to: &str, subject: &str, in_reply_to: &str, body: &str, is_forward: bool) -> String {
    let from_clean = sanitize_header_value(from);
    let to_clean = sanitize_header_value(to);
    let subj_trim = sanitize_header_value(subject);
    let final_subj = if is_forward {
        if subj_trim.to_ascii_lowercase().starts_with("fwd:") {
            subj_trim
        } else if subj_trim.is_empty() {
            "Fwd:".to_string()
        } else {
            format!("Fwd: {subj_trim}")
        }
    } else if subj_trim.to_ascii_lowercase().starts_with("re:") {
        subj_trim
    } else if subj_trim.is_empty() {
        "Re:".to_string()
    } else {
        format!("Re: {subj_trim}")
    };
    let mut msg = String::with_capacity(body.len() + 512);
    msg.push_str(&format!("From: <{from_clean}>\r\n"));
    msg.push_str(&format!("To: <{to_clean}>\r\n"));
    msg.push_str(&format!("Subject: {}\r\n", encode_header_utf8(&final_subj)));
    let irt = sanitize_header_value(in_reply_to);
    if !irt.is_empty() {
        let wrapped = if irt.starts_with('<') && irt.ends_with('>') { irt } else { format!("<{irt}>") };
        msg.push_str(&format!("In-Reply-To: {wrapped}\r\n"));
        msg.push_str(&format!("References: {wrapped}\r\n"));
    }
    let now_s = crate::util::now();
    let domain = from_clean.rsplit_once('@').map(|(_, d)| d).filter(|d| !d.is_empty()).unwrap_or("lumo.local");
    msg.push_str(&format!("Message-ID: <lumo-{now_s}-{}@{domain}>\r\n", std::process::id()));
    msg.push_str("MIME-Version: 1.0\r\n");
    msg.push_str("Content-Type: text/plain; charset=UTF-8\r\n");
    msg.push_str("Content-Transfer-Encoding: 8bit\r\n\r\n");
    for line in body.replace("\r\n", "\n").split('\n') {
        if line.starts_with('.') {
            msg.push('.');
        }
        msg.push_str(line);
        msg.push_str("\r\n");
    }
    msg
}

/// Build a clean RFC 5322 reply message with `In-Reply-To`, `References`, `Re:` subject, and SMTP dot-stuffing.
pub fn build_rfc5322_reply(from: &str, to: &str, subject: &str, in_reply_to: &str, body: &str) -> String {
    build_rfc5322_message(from, to, subject, in_reply_to, body, false)
}

/// Build a clean RFC 5322 forwarded message with optional top note and standard forwarded header block.
pub fn build_rfc5322_forward(
    from: &str,
    to: &str,
    subject: &str,
    original_from: &str,
    original_date: i64,
    original_body: &str,
    note: &str,
) -> String {
    let mut combined = String::with_capacity(note.len() + original_body.len() + 256);
    if !note.trim().is_empty() {
        combined.push_str(note.trim());
        combined.push_str("\n\n");
    }
    combined.push_str("---------- Forwarded message ---------\n");
    if !original_from.trim().is_empty() {
        combined.push_str(&format!("From: {}\n", original_from.trim()));
    }
    if original_date > 0 {
        combined.push_str(&format!("Date: {original_date}\n"));
    }
    if !subject.trim().is_empty() {
        combined.push_str(&format!("Subject: {}\n", subject.trim()));
    }
    combined.push('\n');
    combined.push_str(original_body.trim());
    build_rfc5322_message(from, to, subject, "", &combined, true)
}

fn read_plain_smtp_response(tcp: &mut TcpStream) -> std::result::Result<(u16, String), String> {
    let mut full = String::new();
    let mut line_buf = Vec::with_capacity(256);
    loop {
        line_buf.clear();
        let mut b = [0u8; 1];
        loop {
            let n = tcp.read(&mut b).map_err(|e| format!("SMTP read failed: {e}"))?;
            if n == 0 {
                return Err("SMTP server closed connection".into());
            }
            line_buf.push(b[0]);
            if b[0] == b'\n' || line_buf.len() >= 8192 {
                break;
            }
        }
        let line = String::from_utf8_lossy(&line_buf).trim_end_matches(['\r', '\n']).to_string();
        if !full.is_empty() {
            full.push('\n');
        }
        full.push_str(&line);
        let bytes = line.as_bytes();
        if bytes.len() >= 3 && bytes[0].is_ascii_digit() && bytes[1].is_ascii_digit() && bytes[2].is_ascii_digit() {
            let code = line[..3].parse::<u16>().unwrap_or(0);
            if bytes.get(3) != Some(&b'-') {
                return Ok((code, full));
            }
        } else {
            return Err(format!("Unexpected SMTP reply: {line}"));
        }
    }
}

fn read_tls_smtp_response(tls: &mut TlsStream) -> std::result::Result<(u16, String), String> {
    let mut full = String::new();
    loop {
        let line = tls.read_line()?.trim_end_matches(['\r', '\n']).to_string();
        if !full.is_empty() {
            full.push('\n');
        }
        full.push_str(&line);
        let bytes = line.as_bytes();
        if bytes.len() >= 3 && bytes[0].is_ascii_digit() && bytes[1].is_ascii_digit() && bytes[2].is_ascii_digit() {
            let code = line[..3].parse::<u16>().unwrap_or(0);
            if bytes.get(3) != Some(&b'-') {
                return Ok((code, full));
            }
        } else {
            return Err(format!("Unexpected SMTP reply: {line}"));
        }
    }
}

fn smtp_cmd(tls: &mut TlsStream, cmd: &str, expect_min: u16, expect_max: u16) -> std::result::Result<(u16, String), String> {
    tls.write_all(cmd.as_bytes())?;
    let (code, resp) = read_tls_smtp_response(tls)?;
    if code >= expect_min && code <= expect_max {
        Ok((code, resp))
    } else {
        Err(format!("SMTP {code}: {}", resp.lines().last().unwrap_or(&resp)))
    }
}

/// Send a raw RFC 5322 payload over Schannel TLS SMTP (supports both port 465 implicit TLS
/// and port 587 STARTTLS, with automatic `AUTH PLAIN` / `AUTH LOGIN` negotiation).
fn send_smtp_payload_sync(account: &Account, password: &str, to: &str, payload: &str) -> std::result::Result<(), String> {
    let (host, port) = account.resolved_smtp();
    if host.is_empty() {
        return Err("No SMTP server configured for this account".into());
    }
    let from = sanitize_header_value(&account.email);
    let rcpt = sanitize_header_value(to);
    if from.is_empty() || !rcpt.contains('@') {
        return Err("Valid recipient email address required".into());
    }

    let mut tls = if port == 465 {
        let mut t = TlsStream::connect(&host, port)?;
        let (code, resp) = read_tls_smtp_response(&mut t)?;
        if code != 220 {
            return Err(format!("SMTP greeting failed ({code}): {resp}"));
        }
        t
    } else {
        let addr = (host.as_str(), port)
            .to_socket_addrs()
            .map_err(|e| format!("Could not resolve {host}: {e}"))?
            .next()
            .ok_or_else(|| format!("No address found for {host}"))?;
        let mut tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(6))
            .map_err(|e| format!("Could not connect to {host}:{port}: {e}"))?;
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(8)));
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(8)));
        let (code, resp) = read_plain_smtp_response(&mut tcp)?;
        if code != 220 {
            return Err(format!("SMTP greeting failed ({code}): {resp}"));
        }
        tcp.write_all(b"EHLO lumo.local\r\n").map_err(|e| format!("SMTP write failed: {e}"))?;
        let (c2, r2) = read_plain_smtp_response(&mut tcp)?;
        if c2 != 250 {
            return Err(format!("SMTP EHLO failed ({c2}): {r2}"));
        }
        tcp.write_all(b"STARTTLS\r\n").map_err(|e| format!("SMTP STARTTLS failed: {e}"))?;
        let (c3, r3) = read_plain_smtp_response(&mut tcp)?;
        if c3 != 220 {
            return Err(format!("SMTP STARTTLS rejected ({c3}): {r3}"));
        }
        TlsStream::upgrade(tcp, &host)?
    };

    let (_, ehlo_resp) = smtp_cmd(&mut tls, "EHLO lumo.local\r\n", 250, 250)?;
    let ehlo_up = ehlo_resp.to_ascii_uppercase();
    if ehlo_up.contains("PLAIN") {
        let mut plain = Vec::with_capacity(from.len() + password.len() + 2);
        plain.push(0);
        plain.extend_from_slice(from.as_bytes());
        plain.push(0);
        plain.extend_from_slice(password.as_bytes());
        let b64 = encode_base64(&plain);
        smtp_cmd(&mut tls, &format!("AUTH PLAIN {b64}\r\n"), 235, 235)?;
    } else {
        smtp_cmd(&mut tls, "AUTH LOGIN\r\n", 334, 334)?;
        smtp_cmd(&mut tls, &format!("{}\r\n", encode_base64(from.as_bytes())), 334, 334)?;
        smtp_cmd(&mut tls, &format!("{}\r\n", encode_base64(password.as_bytes())), 235, 235)?;
    }

    smtp_cmd(&mut tls, &format!("MAIL FROM:<{from}>\r\n"), 250, 251)?;
    smtp_cmd(&mut tls, &format!("RCPT TO:<{rcpt}>\r\n"), 250, 251)?;
    smtp_cmd(&mut tls, "DATA\r\n", 354, 354)?;
    tls.write_all(payload.as_bytes())?;
    smtp_cmd(&mut tls, ".\r\n", 250, 250)?;
    let _ = tls.write_all(b"QUIT\r\n");
    Ok(())
}

/// Send an email over Schannel TLS SMTP (supports both port 465 implicit TLS and port 587 STARTTLS,
/// with automatic `AUTH PLAIN` / `AUTH LOGIN` negotiation).
pub fn send_smtp_sync(
    account: &Account,
    password: &str,
    to: &str,
    subject: &str,
    in_reply_to: &str,
    body: &str,
) -> std::result::Result<(), String> {
    let payload = build_rfc5322_reply(&account.email, to, subject, in_reply_to, body);
    send_smtp_payload_sync(account, password, to, &payload)
}

/// Forward / resend an email asynchronously via Schannel SMTP (465/587) with optional top note
/// and standard forwarded header block; posts `Event::Forwarded { uid, ok, err }`.
#[allow(clippy::too_many_arguments)]
pub fn send_forward_async(
    account: Account,
    uid: u32,
    to: String,
    subject: String,
    original_from: String,
    original_date: i64,
    original_body: String,
    note: String,
    post: Post<Event>,
) {
    crate::util::thread("mail-forward", move || {
        let Some(password) = load_password(&account.email) else {
            post(Event::Forwarded { uid, ok: false, err: Some("No saved credentials for this account".into()) });
            return;
        };
        let payload = build_rfc5322_forward(&account.email, &to, &subject, &original_from, original_date, &original_body, &note);
        match send_smtp_payload_sync(&account, &password, &to, &payload) {
            Ok(()) => post(Event::Forwarded { uid, ok: true, err: None }),
            Err(e) => post(Event::Forwarded { uid, ok: false, err: Some(e) }),
        }
    });
}

/// Send an RFC 5322 quick reply asynchronously via Schannel SMTP using stored Credential Manager credentials.
pub fn send_reply_async(
    account: Account,
    uid: u32,
    to: String,
    subject: String,
    in_reply_to: String,
    body: String,
    post: Post<Event>,
) {
    crate::util::thread("mail-reply", move || {
        let Some(password) = load_password(&account.email) else {
            post(Event::ReplySent { uid, ok: false, err: Some("No saved credentials for this account".into()) });
            return;
        };
        match send_smtp_sync(&account, &password, &to, &subject, &in_reply_to, &body) {
            Ok(()) => post(Event::ReplySent { uid, ok: true, err: None }),
            Err(e) => post(Event::ReplySent { uid, ok: false, err: Some(e) }),
        }
    });
}

/// Parse a `mailto:addr@host?subject=...&body=...` URI for unsubscribe delivery.
fn parse_mailto_uri(uri: &str) -> Option<(String, String, String)> {
    let rest = uri.trim().strip_prefix("mailto:").or_else(|| uri.trim().strip_prefix("MAILTO:"))?;
    let (addr, query) = rest.split_once('?').unwrap_or((rest, ""));
    let addr = addr.trim().to_string();
    if !addr.contains('@') {
        return None;
    }
    let mut subject = "Unsubscribe".to_string();
    let mut body = "Unsubscribe".to_string();
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            let decoded = v.replace('+', " ").replace("%20", " ");
            if k.eq_ignore_ascii_case("subject") && !decoded.trim().is_empty() {
                subject = decoded;
            } else if k.eq_ignore_ascii_case("body") && !decoded.trim().is_empty() {
                body = decoded;
            }
        }
    }
    Some((addr, subject, body))
}

/// One-click unsubscribe following RFC 8058 (`POST List-Unsubscribe=One-Click`) -> fallback `mailto:` SMTP
/// -> fallback opening the HTTPS unsubscribe page in the user's browser.
pub fn unsubscribe_async(
    account: Account,
    uid: u32,
    url: Option<String>,
    mailto: Option<String>,
    one_click_post: bool,
    post: Post<Event>,
) {
    crate::util::thread("mail-unsub", move || {
        // Tier 1: RFC 8058 one-click HTTPS POST
        if one_click_post {
            if let Some(u) = url.as_deref().filter(|s| s.starts_with("https://")) {
                if crate::web::post_form(u, "List-Unsubscribe=One-Click").is_ok() {
                    post(Event::Unsubscribed { uid, ok: true, message: "Unsubscribed".into() });
                    return;
                }
            }
        }
        // Tier 2: mailto: unsubscribe via Schannel SMTP
        if let Some(m) = mailto.as_deref() {
            if let Some((addr, subj, body)) = parse_mailto_uri(m) {
                if let Some(password) = load_password(&account.email) {
                    if send_smtp_sync(&account, &password, &addr, &subj, "", &body).is_ok() {
                        post(Event::Unsubscribed { uid, ok: true, message: "Unsubscribe request sent".into() });
                        return;
                    }
                }
            }
        }
        // Tier 3: Open HTTPS unsubscribe URL cleanly in browser
        if let Some(u) = url.as_deref().filter(|s| s.starts_with("https://")) {
            if crate::util::open(u) {
                post(Event::Unsubscribed { uid, ok: true, message: "Opened unsubscribe page".into() });
                return;
            }
        }
        post(Event::Unsubscribed { uid, ok: false, message: "No unsubscribe option available".into() });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_provider_presets_from_email() {
        assert_eq!(Provider::infer("alice@gmail.com"), Provider::Gmail);
        assert_eq!(Provider::infer("bob@outlook.com"), Provider::Outlook);
        assert_eq!(Provider::infer("carol@icloud.com"), Provider::ICloud);
        assert_eq!(Provider::infer("dave@yahoo.com"), Provider::Yahoo);
        assert_eq!(Provider::infer("eve@fastmail.com"), Provider::Fastmail);
        assert_eq!(Provider::infer("frank@company.io"), Provider::Custom);

        let a = Account { email: "alice@gmail.com".into(), host: String::new(), port: 0, provider: None };
        assert_eq!(a.resolved(), ("imap.gmail.com".to_string(), 993));

        let preset = detect_provider("alice@gmail.com");
        assert_eq!(preset.provider, Provider::Gmail);
        assert_eq!(preset.host, "imap.gmail.com");
        assert_eq!(preset.port, 993);
        assert!(preset.setup_url.contains("myaccount.google.com/apppasswords"));
        assert!(detect_provider("bob@hotmail.com").setup_url.contains("account.live.com"));
        assert!(detect_provider("carol@icloud.com").setup_url.contains("apple.com"));
    }

    #[test]
    fn parses_multipart_rich_mime_links_attachments_and_remote_images() {
        let raw = concat!(
            "From: \"Ada Lovelace\" <ada@example.com>\r\n",
            "To: user@example.com\r\n",
            "Cc: team@example.com\r\n",
            "Subject: =?UTF-8?Q?Design_Update?=\r\n",
            "Date: Mon, 28 Dec 2026 11:42:05 +0000\r\n",
            "Content-Type: multipart/mixed; boundary=\"MIX\"\r\n",
            "\r\n",
            "--MIX\r\n",
            "Content-Type: multipart/alternative; boundary=\"ALT\"\r\n",
            "\r\n",
            "--ALT\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n",
            "\r\n",
            "Fallback plain text.\r\n",
            "--ALT\r\n",
            "Content-Type: text/html; charset=utf-8\r\n",
            "Content-Transfer-Encoding: quoted-printable\r\n",
            "\r\n",
            "<html><body><h2>Quarterly Review</h2><p>Read the <a href=\"https://smooth.app/notes\">notes</a>.</p>",
            "<img src=\"https://cdn.smooth.app/banner.png\" alt=\"Banner\"/><img src=\"https://cdn.smooth.app/open.gif\" width=\"1\" height=\"1\"/></body></html>\r\n",
            "--ALT--\r\n",
            "--MIX\r\n",
            "Content-Type: application/pdf; name=\"report.pdf\"\r\n",
            "Content-Disposition: attachment; filename=\"report.pdf\"\r\n",
            "Content-Transfer-Encoding: base64\r\n",
            "\r\n",
            "JVBERi0xLjQ=\r\n",
            "--MIX--\r\n"
        );
        let rich = parse_rich_mime(raw.as_bytes());
        assert_eq!(rich.from_name, "Ada Lovelace");
        assert_eq!(rich.from_addr, "ada@example.com");
        assert_eq!(rich.to, "user@example.com");
        assert_eq!(rich.cc, "team@example.com");
        assert_eq!(rich.subject, "Design Update");
        assert!(rich.blocks.iter().any(|b| matches!(b, MailBlock::Heading(h) if h == "Quarterly Review")));
        assert!(rich.blocks.iter().any(|b| matches!(b, MailBlock::Paragraph(p) if p.contains("Read the notes"))));
        assert!(rich.blocks.iter().any(|b| matches!(b, MailBlock::RemoteImage { url, alt } if url == "https://cdn.smooth.app/banner.png" && alt == "Banner")));
        // 1x1 tracking pixel must be ignored!
        assert!(!rich.blocks.iter().any(|b| matches!(b, MailBlock::RemoteImage { url, .. } if url.contains("open.gif"))));
        assert_eq!(rich.links, vec![MailLink { label: "notes".into(), url: "https://smooth.app/notes".into() }]);
        assert_eq!(rich.attachments, vec![("report.pdf".to_string(), 8)]);
    }

    #[test]
    fn decodes_rfc2047_base64_and_q_headers() {
        assert_eq!(decode_rfc2047("=?UTF-8?B?SGVsbG8gV29ybGQ=?="), "Hello World");
        assert_eq!(decode_rfc2047("=?UTF-8?Q?Caf=C3=A9_Time?="), "Café Time");
        assert_eq!(decode_rfc2047("Re: =?UTF-8?B?VGVzdA==?= =?UTF-8?Q?_Mail?="), "Re: Test Mail");
    }

    #[test]
    fn parses_fetch_item_headers_flags_date_and_snippet() {
        let item = ImapItem {
            line: "* 12 FETCH (UID 402 FLAGS (\\Recent) INTERNALDATE \"28-Dec-2026 11:42:05 +0000\" BODY[HEADER.FIELDS (FROM SUBJECT DATE)] {80} BODY[TEXT]<0> {64})".into(),
            literals: vec![
                b"From: \"Maya Lin\" <maya@example.com>\r\nSubject: =?UTF-8?Q?Lunch_at_12:30?=\r\n\r\n".to_vec(),
                b"<html><style>body{color:red}</style><body><p>Hey! Are we still on for lunch?</p></body></html>".to_vec(),
            ],
        };
        let msg = parse_fetch_item(&item).unwrap();
        assert_eq!(msg.uid, 402);
        assert!(msg.unread);
        assert_eq!(msg.from_name, "Maya Lin");
        assert_eq!(msg.from_email, "maya@example.com");
        assert_eq!(msg.subject, "Lunch at 12:30");
        assert_eq!(msg.snippet, "Hey! Are we still on for lunch?");
        assert_eq!(msg.at, parse_imap_date("28-Dec-2026 11:42:05 +0000").unwrap());
    }

    #[test]
    fn strip_html_and_rich_mime_handle_spanish_multibyte_chars_in_head_style_and_tags() {
        // Reproduces exact crash: multibyte UTF-8 `'ó'`/`'ñ'`/`'á'` inside `<head>`, `<style>`,
        // `<script>`, and unclosed/short tags where byte offsets straddle char boundaries!
        let html = concat!(
            "<html><head><title>Confirmación de envío — Español ñ</title>",
            "<style>/* notificación rápida */ body { font-family: 'Segoe UI'; }</style>",
            "<script>var msg = '¡Atención! código único';</script></head>",
            "<body><h2>Confirmación</h2><p>Tu pedido llegó mañana con éxito: óñáéíú.</p>",
            "<a href=\"https://smooth.app/es\">Abrir información</a><ó></body></html>"
        );
        let plain = strip_html(html);
        assert!(plain.contains("Confirmación"));
        assert!(plain.contains("éxito: óñáéíú"));
        assert!(!plain.contains("font-family"));
        assert!(!plain.contains("var msg"));

        let mut cids = HashMap::new();
        let (blocks, links) = parse_html_to_blocks(html, &mut cids);
        assert!(blocks.iter().any(|b| matches!(b, MailBlock::Heading(h) if h == "Confirmación")));
        assert!(blocks.iter().any(|b| matches!(b, MailBlock::Paragraph(p) if p.contains("éxito: óñáéíú"))));
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].label, "Abrir información");

        // Also test `parse_list_line` with non-ASCII prefix never panicking.
        assert!(parse_list_line("* óñáéíú", None).is_none());
    }

    #[test]
    fn credential_manager_roundtrip_and_cleanup() {
        let target = format!("SmoothShell:Test:{}", std::process::id());
        delete_password_at(&target);
        assert!(load_password_at(&target).is_none());
        save_password_at(&target, "test@example.com", "app-pass-1234").unwrap();
        assert_eq!(load_password_at(&target).as_deref(), Some("app-pass-1234"));
        delete_password_at(&target);
        assert!(load_password_at(&target).is_none());
    }

    #[test]
    fn parses_list_folders_across_providers_and_compresses_uids() {
        // Gmail with RFC 6154 SPECIAL-USE flags
        let gmail = [
            r#"* LIST (\HasNoChildren) "/" "INBOX""#,
            r#"* LIST (\HasChildren \Noselect) "/" "[Gmail]""#,
            r#"* LIST (\All \HasNoChildren) "/" "[Gmail]/All Mail""#,
            r#"* LIST (\Flagged \HasNoChildren) "/" "[Gmail]/Starred""#,
            r#"* LIST (\HasNoChildren \Sent) "/" "[Gmail]/Sent Mail""#,
            r#"* LIST (\HasNoChildren \Trash) "/" "[Gmail]/Trash""#,
        ];
        let g = parse_list_folders(&gmail);
        assert_eq!(g.mailbox_for(MailFolder::Inbox), Some("INBOX"));
        assert_eq!(g.mailbox_for(MailFolder::Starred), Some("[Gmail]/Starred"));
        assert_eq!(g.mailbox_for(MailFolder::Sent), Some("[Gmail]/Sent Mail"));
        assert_eq!(g.mailbox_for(MailFolder::Archive), Some("[Gmail]/All Mail"));
        assert_eq!(g.mailbox_for(MailFolder::Trash), Some("[Gmail]/Trash"));

        // Outlook / Fastmail with explicit \Archive and no \Flagged mailbox
        let outlook = [
            r#"* LIST (\HasNoChildren) "/" "INBOX""#,
            r#"* LIST (\HasNoChildren \Archive) "/" "Archive""#,
            r#"* LIST (\HasNoChildren \Sent) "/" "Sent Items""#,
            r#"* LIST (\HasNoChildren \Trash) "/" "Deleted Items""#,
        ];
        let o = parse_list_folders(&outlook);
        assert_eq!(o.mailbox_for(MailFolder::Sent), Some("Sent Items"));
        assert_eq!(o.mailbox_for(MailFolder::Archive), Some("Archive"));
        assert_eq!(o.mailbox_for(MailFolder::Trash), Some("Deleted Items"));
        assert_eq!(o.mailbox_for(MailFolder::Starred), None);

        // Plain IMAP server without RFC 6154 flags (fallback by mailbox name)
        let plain = [
            r#"* LIST () "." "INBOX""#,
            r#"* LIST () "." "INBOX.Sent""#,
            r#"* LIST () "." "INBOX.Trash""#,
            r#"* LIST () "." "INBOX.Archive""#,
        ];
        let p = parse_list_folders(&plain);
        assert_eq!(p.mailbox_for(MailFolder::Sent), Some("INBOX.Sent"));
        assert_eq!(p.mailbox_for(MailFolder::Trash), Some("INBOX.Trash"));
        assert_eq!(p.mailbox_for(MailFolder::Archive), Some("INBOX.Archive"));

        // Spanish Gmail with RFC 6154 SPECIAL-USE flags AND localized mailbox names
        let gmail_es = [
            r#"* LIST (\HasNoChildren) "/" "INBOX""#,
            r#"* LIST (\HasChildren \Noselect) "/" "[Gmail]""#,
            r#"* LIST (\All \HasNoChildren) "/" "[Gmail]/Todos""#,
            r#"* LIST (\Drafts \HasNoChildren) "/" "[Gmail]/Borradores""#,
            r#"* LIST (\HasNoChildren \Sent) "/" "[Gmail]/Enviados""#,
            r#"* LIST (\Flagged \HasNoChildren) "/" "[Gmail]/Destacados""#,
            r#"* LIST (\HasNoChildren \Trash) "/" "[Gmail]/Papelera""#,
        ];
        let es = parse_list_folders(&gmail_es);
        assert_eq!(es.mailbox_for(MailFolder::Inbox), Some("INBOX"));
        assert_eq!(es.mailbox_for(MailFolder::Starred), Some("[Gmail]/Destacados"));
        assert_eq!(es.mailbox_for(MailFolder::Sent), Some("[Gmail]/Enviados"));
        assert_eq!(es.mailbox_for(MailFolder::Archive), Some("[Gmail]/Todos"));
        assert_eq!(es.mailbox_for(MailFolder::Trash), Some("[Gmail]/Papelera"));

        // Spanish Gmail without SPECIAL-USE flags (pure name fallback) + IMAP literal mailbox name
        let literal_items = vec![
            ImapItem { line: r#"* LIST (\HasNoChildren) "/" "INBOX""#.into(), literals: vec![] },
            ImapItem { line: r#"* LIST (\HasNoChildren \Sent) "/" {16}"#.into(), literals: vec![b"[Gmail]/Enviados".to_vec()] },
            ImapItem { line: r#"* LIST (\HasNoChildren) "/" "[Gmail]/Papelera""#.into(), literals: vec![] },
            ImapItem { line: r#"* LIST (\HasNoChildren) "/" "[Gmail]/Destacados""#.into(), literals: vec![] },
            ImapItem { line: r#"* LIST (\HasNoChildren) "/" "[Gmail]/Todos""#.into(), literals: vec![] },
        ];
        let lit = parse_list_items(&literal_items);
        assert_eq!(lit.mailbox_for(MailFolder::Sent), Some("[Gmail]/Enviados"));
        assert_eq!(lit.mailbox_for(MailFolder::Trash), Some("[Gmail]/Papelera"));
        assert_eq!(lit.mailbox_for(MailFolder::Starred), Some("[Gmail]/Destacados"));
        assert_eq!(lit.mailbox_for(MailFolder::Archive), Some("[Gmail]/Todos"));

        // Sent message formats `To:` recipient when sent by own account, and empty BODY[TEXT] before headers stays safe
        let sent_item = ImapItem {
            line: r#"* 5 FETCH (UID 91 FLAGS (\Seen) INTERNALDATE "29-Dec-2026 10:00:00 +0000" BODY[TEXT]<0> "" BODY[HEADER.FIELDS (FROM TO SUBJECT DATE)] {90})"#.into(),
            literals: vec![b"From: Me <me@gmail.com>\r\nTo: \"Alex Rivera\" <alex@example.com>\r\nSubject: Project update\r\n\r\n".to_vec()],
        };
        let sent_msg = parse_fetch_item_for(&sent_item, MailFolder::Sent, "me@gmail.com").unwrap();
        assert_eq!(sent_msg.folder, MailFolder::Sent);
        assert_eq!(sent_msg.from_name, "To: Alex Rivera");
        assert_eq!(sent_msg.from_email, "alex@example.com");
        assert_eq!(sent_msg.subject, "Project update");

        // UID compression
        assert_eq!(compress_uids(&[]), "");
        assert_eq!(compress_uids(&[0]), "");
        assert_eq!(compress_uids(&[42]), "42");
        assert_eq!(compress_uids(&[5, 3, 4, 1, 9, 4, 10]), "1,3:5,9:10");
        assert_eq!(MailFolder::ALL.len(), 5);
        assert_eq!(MailFolder::Trash.label(), "Trash");
    }

    #[test]
    fn parses_unsubscribe_headers_smtp_presets_and_builds_rfc5322_reply() {
        // Provider SMTP resolution (465 implicit TLS vs 587 STARTTLS)
        let gm = Account { email: "a@gmail.com".into(), host: String::new(), port: 0, provider: None };
        assert_eq!(gm.resolved_smtp(), ("smtp.gmail.com".to_string(), 465));
        let ol = Account { email: "b@outlook.com".into(), host: String::new(), port: 0, provider: None };
        assert_eq!(ol.resolved_smtp(), ("smtp-mail.outlook.com".to_string(), 587));
        let ic = Account { email: "c@icloud.com".into(), host: String::new(), port: 0, provider: None };
        assert_eq!(ic.resolved_smtp(), ("smtp.mail.me.com".to_string(), 587));
        let custom = Account { email: "d@example.org".into(), host: "imap.example.org".into(), port: 993, provider: Some(Provider::Custom) };
        assert_eq!(custom.resolved_smtp(), ("smtp.example.org".to_string(), 587));

        // List-Unsubscribe + List-Unsubscribe-Post + Message-ID + Reply-To parsing in parse_rich_mime
        let raw = concat!(
            "From: Newsletter <news@example.com>\r\n",
            "Reply-To: Support Team <reply@example.com>\r\n",
            "Message-ID: <msg-99@example.com>\r\n",
            "List-Unsubscribe: <mailto:unsub@example.com?subject=unsubscribe>, <https://example.com/unsub/abc>\r\n",
            "List-Unsubscribe-Post: List-Unsubscribe=One-Click\r\n",
            "Subject: Weekly Digest\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n\r\n",
            "Hello world.\r\n"
        );
        let rich = parse_rich_mime(raw.as_bytes());
        assert_eq!(rich.message_id, "<msg-99@example.com>");
        assert_eq!(rich.reply_to, "reply@example.com");
        assert_eq!(rich.list_unsubscribe_url.as_deref(), Some("https://example.com/unsub/abc"));
        assert_eq!(rich.list_unsubscribe_mailto.as_deref(), Some("mailto:unsub@example.com?subject=unsubscribe"));
        assert!(rich.list_unsubscribe_post);

        // RFC 5322 reply formatting + dot-stuffing + CRLF injection stripping
        let reply = build_rfc5322_reply("me@gmail.com", "ada@example.com", "Project Update\r\nBcc: bad@x", "<msg-99@example.com>", "Thanks!\n.leading dot");
        assert!(reply.contains("Subject: Re: Project UpdateBcc: bad@x\r\n"));
        assert!(reply.contains("In-Reply-To: <msg-99@example.com>\r\n"));
        assert!(reply.contains("References: <msg-99@example.com>\r\n"));
        assert!(reply.contains("..leading dot\r\n"));
        assert_eq!(encode_base64(b"hello"), "aGVsbG8=");
        let (addr, subj, _) = parse_mailto_uri("mailto:unsub@example.com?subject=Remove%20Me").unwrap();
        assert_eq!(addr, "unsub@example.com");
        assert_eq!(subj, "Remove Me");

        // RFC 5322 forward formatting + local disk header cache roundtrip
        let fwd = build_rfc5322_forward("me@gmail.com", "bob@example.com", "Invoice #42", "billing@acme.com", 1_767_000_000, "Total: $99", "FYI see below");
        assert!(fwd.contains("Subject: Fwd: Invoice #42\r\n"));
        assert!(fwd.contains("FYI see below"));
        assert!(fwd.contains("---------- Forwarded message ---------"));
        assert!(fwd.contains("From: billing@acme.com"));
        assert!(fwd.contains("Total: $99"));

        let cache_file = std::env::temp_dir().join(format!("lumo-mail-cache-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&cache_file);
        let sample = vec![Message {
            account: "me@gmail.com".into(),
            uid: 77,
            from_name: "Ada \"Lovelace\"".into(),
            from_email: "ada@example.com".into(),
            subject: "Design\nNotes".into(),
            snippet: "Quick update".into(),
            at: 1_767_000_123,
            unread: true,
            starred: true,
            folder: MailFolder::Inbox,
        }];
        save_cached_folder_at(&cache_file, "me@gmail.com", MailFolder::Inbox, &sample);
        let loaded = load_cached_folder_at(&cache_file, "me@gmail.com", MailFolder::Inbox);
        assert_eq!(loaded, sample);
        assert!(load_cached_folder_at(&cache_file, "me@gmail.com", MailFolder::Trash).is_empty());

        // Pruning deleted UIDs removes them immediately from Inbox AND Starred without touching other accounts/UIDs.
        let mut starred_copy = sample[0].clone();
        starred_copy.folder = MailFolder::Starred;
        let kept_msg = Message {
            account: "me@gmail.com".into(),
            uid: 78,
            from_name: "Bob".into(),
            from_email: "bob@example.com".into(),
            subject: "Keep me".into(),
            snippet: "Still here".into(),
            at: 1_767_000_200,
            unread: false,
            starred: false,
            folder: MailFolder::Inbox,
        };
        save_cached_folder_at(&cache_file, "me@gmail.com", MailFolder::Inbox, &[sample[0].clone(), kept_msg.clone()]);
        save_cached_folder_at(&cache_file, "me@gmail.com", MailFolder::Starred, &[starred_copy]);
        remove_cached_uids_at(&cache_file, "me@gmail.com", MailFolder::Inbox, &[77]);
        assert_eq!(load_cached_folder_at(&cache_file, "me@gmail.com", MailFolder::Inbox), vec![kept_msg]);
        assert!(load_cached_folder_at(&cache_file, "me@gmail.com", MailFolder::Starred).is_empty());
        let _ = std::fs::remove_file(&cache_file);
    }

    #[test]
    fn imap_delete_plans_cover_gmail_move_copy_fallback_starred_and_permanent_trash() {
        // 1. Gmail Inbox with MOVE capability -> single RFC 6851 UID MOVE to [Gmail]/Trash.
        let gmail_move = build_delete_commands("42,45:46", MailFolder::Inbox, Some("[Gmail]/Trash"), true, true);
        assert_eq!(gmail_move.pre_clear_flag, None);
        assert_eq!(gmail_move.move_cmd.as_deref(), Some("UID MOVE 42,45:46 \"[Gmail]/Trash\""));
        assert!(gmail_move.fallback_cmds.is_empty());
        assert_eq!(gmail_move.expunge_cmd, None);

        // 2. Non-MOVE IMAP server -> UID COPY to Trash + \Deleted + UID EXPUNGE (or EXPUNGE).
        let copy_fallback = build_delete_commands("42", MailFolder::Inbox, Some("[Gmail]/Trash"), false, true);
        assert_eq!(copy_fallback.move_cmd, None);
        assert_eq!(
            copy_fallback.fallback_cmds,
            vec![
                "UID COPY 42 \"[Gmail]/Trash\"".to_string(),
                "UID STORE 42 +FLAGS.SILENT (\\Deleted)".to_string(),
            ]
        );
        assert_eq!(copy_fallback.expunge_cmd.as_deref(), Some("UID EXPUNGE 42"));

        // 3. Deleting from Starred clears \Flagged AND moves to Trash cleanly.
        let starred = build_delete_commands("99", MailFolder::Starred, Some("[Gmail]/Trash"), true, true);
        assert_eq!(starred.pre_clear_flag.as_deref(), Some("UID STORE 99 -FLAGS.SILENT (\\Flagged)"));
        assert_eq!(starred.move_cmd.as_deref(), Some("UID MOVE 99 \"[Gmail]/Trash\""));

        // 4. Deleting from Trash permanently expunges with UID EXPUNGE (UIDPLUS) or EXPUNGE.
        let trash_uidplus = build_delete_commands("10:12", MailFolder::Trash, Some("[Gmail]/Trash"), true, true);
        assert_eq!(trash_uidplus.move_cmd, None);
        assert_eq!(trash_uidplus.fallback_cmds, vec!["UID STORE 10:12 +FLAGS.SILENT (\\Deleted)".to_string()]);
        assert_eq!(trash_uidplus.expunge_cmd.as_deref(), Some("UID EXPUNGE 10:12"));

        let trash_rfc3501 = build_delete_commands("10:12", MailFolder::Trash, Some("Trash"), false, false);
        assert_eq!(trash_rfc3501.expunge_cmd.as_deref(), Some("EXPUNGE"));
    }

    #[test]
    fn proton_mail_bridge_preset_and_loopback_validation_rules() {
        assert_eq!(Provider::infer("alice@proton.me"), Provider::Proton);
        assert_eq!(Provider::infer("alice@protonmail.com"), Provider::Proton);
        assert_eq!(Provider::infer("alice@pm.me"), Provider::Proton);
        assert_eq!(Provider::from_name("proton"), Some(Provider::Proton));
        assert_eq!(Provider::from_name("Proton Mail"), Some(Provider::Proton));

        let acc = Account { email: "alice@proton.me".into(), host: String::new(), port: 0, provider: None };
        assert_eq!(acc.resolved(), ("127.0.0.1".into(), 1143));
        assert_eq!(acc.resolved_smtp(), ("127.0.0.1".into(), 1025));

        // Self-signed cert validation bypass is strictly restricted to loopback hosts.
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("localhost"));
        assert!(is_loopback_host("::1"));
        assert!(!is_loopback_host("imap.gmail.com"));
        assert!(!is_loopback_host("127.0.0.2"));
        assert!(!is_loopback_host("localhost.evil.com"));
    }

    #[test]
    fn new_mail_tracker_baselines_first_poll_and_dedups_arrivals() {
        let mk = |acct: &str, uid: u32, unread: bool| Message {
            account: acct.into(),
            uid,
            from_name: "Alice".into(),
            from_email: "alice@example.com".into(),
            subject: format!("Msg {uid}"),
            snippet: "Hello".into(),
            at: 1_767_000_000 + uid as i64,
            unread,
            starred: false,
            folder: MailFolder::Inbox,
        };
        let mut tr = NewMailTracker::new();
        // Baseline: existing unread messages must NOT spam alerts on startup.
        assert!(tr.ingest(&[mk("me@gmail.com", 10, true), mk("me@gmail.com", 11, false)]).is_empty());
        // Same UIDs re-polled -> still 0 alerts.
        assert!(tr.ingest(&[mk("me@gmail.com", 10, true), mk("me@gmail.com", 11, false)]).is_empty());
        // New unread UID 12 + already-read UID 13 -> alerts ONLY for UID 12!
        let arrived = tr.ingest(&[
            mk("me@gmail.com", 10, true),
            mk("me@gmail.com", 12, true),
            mk("me@gmail.com", 13, false),
        ]);
        assert_eq!(arrived.len(), 1);
        assert_eq!(arrived[0].uid, 12);
        // Re-polling UID 12 -> no duplicate alert!
        assert!(tr.ingest(&[mk("me@gmail.com", 10, true), mk("me@gmail.com", 12, true)]).is_empty());
    }

    #[test]
    #[ignore = "requires internet access to imap.gmail.com:993"]
    fn schannel_tls_connects_to_real_imap_server() {
        let imap = Imap::connect("imap.gmail.com", 993).unwrap();
        imap.logout();
    }
}
