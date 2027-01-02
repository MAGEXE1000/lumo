//! High-speed local Wi-Fi Native Lumo Drop (Android ↔ PC) server.
//!
//! Zero external crates, zero cloud, **0.0% idle CPU**:
//! - Blocking `TcpListener::accept()` on `0.0.0.0:48321` (fallback to OS ephemeral port).
//!   Woken cleanly on `stop()` via a loopback TCP connect.
//! - Blocking `UdpSocket::recv_from()` discovery responder on `0.0.0.0:48322`.
//!   Replies directly with `LUMO_HERE:<pc_id>:<tcp_port>:<pc_name>` on matching
//!   `LUMO_DISCOVER:<pc_id>` (or `LUMO_DISCOVER:*` while QR pairing is open).
//!   Woken cleanly on `stop()` via a loopback UDP datagram.
//! - Dual-use QR code URL (`http://<lan_ip>:<tcp_port>/?t=<session_pin>`) works for both
//!   one-time Native Android pairing (`POST /api/pair`) and the mobile PWA fallback (`GET /`).
//! - Streams uploads & downloads in **128 KB chunks** directly to/from disk
//!   (`%USERPROFILE%\Downloads\Lumo Drop\`) with zero full-file RAM buffering.

pub use lumo_core::config::PairedPhone;

use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const DEFAULT_PORT: u16 = 48321;
pub const UDP_DISCOVERY_PORT: u16 = 48322;
pub const DROP_APK_VERSION_CODE: u32 = 6;
pub const DROP_APK_VERSION_NAME: &str = "1.2.2";
const CHUNK_SIZE: usize = 128 * 1024;
const FILE_BUF_SIZE: usize = 512 * 1024;
const MAX_TEXT_BYTES: usize = 256 * 1024;
const MAX_PAIR_BODY_BYTES: usize = 1024;
const WAKE_UDP_PAYLOAD: &[u8] = b"LUMO_WAKE";
const DISCOVER_PREFIX: &str = "LUMO_DISCOVER:";
const APK_FALLBACK_URL: &str = "https://github.com/MAGEXE1000/lumo/releases/latest/download/lumo-drop.apk";

/// Compute a deterministic 6-hex-char hash prefix of the APK bytes and return
/// `(filename, download_path)`, e.g. `("drop-v1.2.2-a1b2c3.apk", "/download/drop-v1.2.2-a1b2c3.apk")`.
pub fn apk_download_filename_and_path(bytes: &[u8]) -> (String, String) {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let hash6 = format!("{:06x}", (h ^ (h >> 24)) & 0x00FF_FFFF);
    let fname = format!("drop-v{DROP_APK_VERSION_NAME}-{hash6}.apk");
    let path = format!("/download/{fname}");
    (fname, path)
}

#[derive(Clone, Debug)]
struct CachedApkMeta {
    path: PathBuf,
    len: u64,
    mtime: Option<SystemTime>,
    filename: String,
    download_path: String,
    hash6: String,
}

static RNG_COUNTER: AtomicU64 = AtomicU64::new(1);

/// A file currently exposed from Lumo's File Shelf for 1-tap download on the phone.
#[derive(Clone, Debug)]
pub struct SharedFile {
    pub id: u64,
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
}

/// Real-time events emitted by `DropServer` back to the UI thread.
#[derive(Clone, Debug)]
pub enum DropEvent {
    Incoming { name: String, done: u64, total: u64, batch: Option<(u32, u32)> },
    Received { path: PathBuf, name: String, size: u64 },
    Canceled { name: String },
    TextReceived(String),
    Paired(PairedPhone),
}

/// Options used to configure a `DropServer` instance (also used by headless unit tests).
#[derive(Clone, Debug)]
pub struct DropServerOptions {
    pub pc_id: String,
    pub tcp_port: u16,
    pub udp_port: u16,
    pub paired_tokens: Vec<String>,
    pub qr_open: bool,
    pub require_lan_ip: bool,
    /// Optional APK path override for unit tests (`Some(None)` forces `302` fallback).
    pub apk_override: Option<Option<PathBuf>>,
}

impl Default for DropServerOptions {
    fn default() -> Self {
        Self {
            pc_id: String::new(),
            tcp_port: DEFAULT_PORT,
            udp_port: UDP_DISCOVERY_PORT,
            paired_tokens: Vec::new(),
            qr_open: true,
            require_lan_ip: true,
            apk_override: None,
        }
    }
}

struct SharedState {
    pc_id: String,
    pc_name: String,
    lan_ip: Mutex<String>,
    tcp_port: u16,
    udp_port: u16,
    running: AtomicBool,
    qr_open: AtomicBool,
    session_pin: Mutex<String>,
    paired_tokens: Mutex<Vec<String>>,
    shelf: Mutex<Vec<SharedFile>>,
    apk_override: Option<Option<PathBuf>>,
    apk_cache: Mutex<Option<CachedApkMeta>>,
}

impl SharedState {
    fn active_pin(&self) -> String {
        self.session_pin.lock().map(|g| g.clone()).unwrap_or_default()
    }

    fn active_lan_ip(&self) -> String {
        self.lan_ip.lock().map(|g| g.clone()).unwrap_or_default()
    }

    fn qr_is_open(&self) -> bool {
        self.qr_open.load(Ordering::Relaxed)
    }

    fn is_paired_token(&self, candidate: &str) -> bool {
        let c = candidate.trim();
        if c.is_empty() {
            return false;
        }
        let Ok(guard) = self.paired_tokens.lock() else { return false };
        guard.iter().any(|tok| eq_secret_ci(tok, c))
    }

    fn add_paired_token(&self, token: &str) {
        let t = token.trim().to_ascii_lowercase();
        if t.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.paired_tokens.lock() {
            if !guard.iter().any(|existing| eq_secret_ci(existing, &t)) {
                guard.push(t);
            }
        }
    }

    fn is_session_pin_valid(&self, candidate: &str) -> bool {
        if !self.qr_is_open() {
            return false;
        }
        let pin = self.active_pin();
        !pin.is_empty() && eq_secret_ci(&pin, candidate.trim())
    }

    fn is_transfer_authorized(&self, header_token: Option<&str>, query_token: Option<&str>) -> bool {
        if let Some(tok) = header_token {
            if self.is_paired_token(tok) {
                return true;
            }
        }
        if let Some(tok) = query_token {
            if self.is_paired_token(tok) || self.is_session_pin_valid(tok) {
                return true;
            }
        }
        false
    }
}

pub struct DropServer {
    pub url: String,
    pub pin: String,
    pub lan_ip: String,
    pub port: u16,
    pub udp_port: u16,
    pub pc_id: String,
    pub pc_name: String,
    shared: Arc<SharedState>,
    tcp_thread: Option<JoinHandle<()>>,
    udp_thread: Option<JoinHandle<()>>,
}

impl DropServer {
    /// Start the production local Wi-Fi Native Lumo Drop server (TCP `48321`, UDP `48322`).
    pub fn start(
        pc_id: String,
        paired_tokens: Vec<String>,
        qr_open: bool,
        on_event: Arc<dyn Fn(DropEvent) + Send + Sync>,
    ) -> Result<DropServer, String> {
        Self::start_with_options(
            DropServerOptions {
                pc_id,
                tcp_port: DEFAULT_PORT,
                udp_port: UDP_DISCOVERY_PORT,
                paired_tokens,
                qr_open,
                require_lan_ip: qr_open,
                apk_override: None,
            },
            on_event,
        )
    }

    /// Start the server with explicit port / LAN options (used by production and unit tests).
    pub fn start_with_options(
        opts: DropServerOptions,
        on_event: Arc<dyn Fn(DropEvent) + Send + Sync>,
    ) -> Result<DropServer, String> {
        let detected = detect_lan_ipv4();
        let lan_ip = match detected {
            Some(ip) => ip.to_string(),
            None if opts.require_lan_ip => {
                return Err("No active Wi-Fi or local network detected".to_string());
            }
            None => "127.0.0.1".to_string(),
        };

        let listener = if opts.tcp_port == 0 {
            TcpListener::bind(("0.0.0.0", 0))
        } else {
            TcpListener::bind(("0.0.0.0", opts.tcp_port))
                .or_else(|_| TcpListener::bind(("0.0.0.0", 0)))
        }
        .map_err(|e| format!("Could not start local server: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("Could not read local port: {e}"))?
            .port();

        // Bind blocking UDP discovery responder (0.0% idle CPU).
        let udp_sock = if opts.udp_port == 0 {
            UdpSocket::bind(("0.0.0.0", 0)).ok()
        } else {
            UdpSocket::bind(("0.0.0.0", opts.udp_port)).ok()
        };
        let bound_udp_port = udp_sock
            .as_ref()
            .and_then(|s| s.local_addr().ok())
            .map(|a| a.port())
            .unwrap_or(0);

        let pc_id = if opts.pc_id.len() == 16 && opts.pc_id.bytes().all(|b| b.is_ascii_hexdigit()) {
            opts.pc_id.to_ascii_lowercase()
        } else {
            make_hex(8)
        };
        let pc_name = pc_hostname();
        let pin = make_pin();
        let url = format!("http://{lan_ip}:{port}/?t={pin}");

        let clean_tokens: Vec<String> = opts
            .paired_tokens
            .into_iter()
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .collect();

        let shared = Arc::new(SharedState {
            pc_id: pc_id.clone(),
            pc_name: pc_name.clone(),
            lan_ip: Mutex::new(lan_ip.clone()),
            tcp_port: port,
            udp_port: bound_udp_port,
            running: AtomicBool::new(true),
            qr_open: AtomicBool::new(opts.qr_open),
            session_pin: Mutex::new(pin.clone()),
            paired_tokens: Mutex::new(clean_tokens),
            shelf: Mutex::new(Vec::new()),
            apk_override: opts.apk_override,
            apk_cache: Mutex::new(None),
        });

        let tcp_shared = shared.clone();
        let tcp_cb = on_event.clone();
        let tcp_thread = thread::Builder::new()
            .name("lumo-drop-tcp".into())
            .spawn(move || {
                while tcp_shared.running.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if !tcp_shared.running.load(Ordering::Relaxed) {
                                break;
                            }
                            let st = tcp_shared.clone();
                            let cb = tcp_cb.clone();
                            let _ = thread::Builder::new().name("lumo-drop-conn".into()).spawn(move || {
                                let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
                                let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
                                let _ = stream.set_nodelay(true);
                                let _ = handle_conn(stream, &st, &cb);
                            });
                        }
                        Err(e) => {
                            if !tcp_shared.running.load(Ordering::Relaxed) {
                                break;
                            }
                            if e.kind() != std::io::ErrorKind::Interrupted {
                                thread::sleep(Duration::from_millis(50));
                            }
                        }
                    }
                }
            })
            .map_err(|e| format!("Could not spawn drop TCP thread: {e}"))?;

        let udp_thread = udp_sock.and_then(|sock| {
            let udp_shared = shared.clone();
            thread::Builder::new()
                .name("lumo-drop-udp".into())
                .spawn(move || run_udp_discovery(sock, &udp_shared))
                .ok()
        });

        Ok(DropServer {
            url,
            pin,
            lan_ip,
            port,
            udp_port: bound_udp_port,
            pc_id,
            pc_name,
            shared,
            tcp_thread: Some(tcp_thread),
            udp_thread,
        })
    }

    /// Open or close the temporary QR pairing & Web PWA session without restarting sockets.
    /// When opening, refreshes LAN IPv4 and generates a fresh 6-hex `session_pin`.
    /// Returns `Err` if opening and no active LAN IPv4 can be detected.
    pub fn set_qr_open(&mut self, open: bool) -> Result<(), String> {
        if open {
            let ip = detect_lan_ipv4()
                .ok_or_else(|| "No active Wi-Fi or local network detected".to_string())?;
            let new_pin = make_pin();
            self.lan_ip = ip.to_string();
            self.pin = new_pin.clone();
            self.url = format!("http://{}:{}/?t={}", self.lan_ip, self.port, self.pin);
            if let Ok(mut g) = self.shared.lan_ip.lock() {
                *g = self.lan_ip.clone();
            }
            if let Ok(mut g) = self.shared.session_pin.lock() {
                *g = new_pin;
            }
            self.shared.qr_open.store(true, Ordering::Release);
        } else {
            self.shared.qr_open.store(false, Ordering::Release);
        }
        Ok(())
    }

    pub fn is_qr_open(&self) -> bool {
        self.shared.qr_is_open()
    }

    /// Replace the live set of authorized paired-phone tokens immediately.
    pub fn set_paired_tokens(&self, tokens: Vec<String>) {
        if let Ok(mut g) = self.shared.paired_tokens.lock() {
            *g = tokens
                .into_iter()
                .map(|t| t.trim().to_ascii_lowercase())
                .filter(|t| !t.is_empty())
                .collect();
        }
    }

    /// Synchronize the current File Shelf entries so the phone can download them immediately.
    pub fn sync_shelf(&self, files: Vec<SharedFile>) {
        if let Ok(mut guard) = self.shared.shelf.lock() {
            *guard = files;
        }
    }

    /// Gracefully stop both blocking TCP and UDP listener threads with immediate loopback wake.
    pub fn stop(&mut self) {
        if !self.shared.running.swap(false, Ordering::SeqCst) {
            return;
        }
        // Wake blocking TcpListener::accept().
        let addr = std::net::SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
        let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(200));

        // Wake blocking UdpSocket::recv_from().
        if self.udp_port > 0 {
            if let Ok(sock) = UdpSocket::bind("127.0.0.1:0") {
                let _ = sock.send_to(WAKE_UDP_PAYLOAD, (Ipv4Addr::LOCALHOST, self.udp_port));
            }
        }

        if let Some(t) = self.tcp_thread.take() {
            let _ = t.join();
        }
        if let Some(t) = self.udp_thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for DropServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_udp_discovery(sock: UdpSocket, shared: &SharedState) {
    let safe_name = sanitize_udp_field(&shared.pc_name);
    let reply_4 = format!("LUMO_HERE:{}:{}:{safe_name}", shared.pc_id, shared.tcp_port);
    let reply_4_bytes = reply_4.as_bytes();
    let mut buf = [0u8; 512];

    while shared.running.load(Ordering::Relaxed) {
        match sock.recv_from(&mut buf) {
            Ok((n, src)) => {
                if !shared.running.load(Ordering::Relaxed) {
                    break;
                }
                let raw = &buf[..n];
                if raw == WAKE_UDP_PAYLOAD {
                    continue;
                }
                let Ok(msg) = std::str::from_utf8(raw) else { continue };
                let Some(target) = msg.trim().strip_prefix(DISCOVER_PREFIX) else { continue };
                let target = target.trim();
                if eq_secret_ci(target, &shared.pc_id) {
                    // Always 4 fields when queried by specific pc_id — never leak session_pin!
                    let _ = sock.send_to(reply_4_bytes, src);
                } else if target == "*" && shared.qr_is_open() {
                    // 5 fields only while QR pairing is open for zero-second-scan auto-pair!
                    let pin = shared.active_pin();
                    if !pin.is_empty() {
                        let reply_5 = format!("{reply_4}:{pin}");
                        let _ = sock.send_to(reply_5.as_bytes(), src);
                    }
                }
            }
            Err(e) => {
                if !shared.running.load(Ordering::Relaxed) {
                    break;
                }
                // On Windows, ICMP port-unreachable can raise ConnectionReset (10054) on UDP sockets.
                if !matches!(
                    e.kind(),
                    std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::Interrupted
                        | std::io::ErrorKind::WouldBlock
                ) {
                    thread::sleep(Duration::from_millis(20));
                }
            }
        }
    }
}

fn sanitize_udp_field(s: &str) -> String {
    let out: String = s
        .chars()
        .filter(|c| !c.is_control() && *c != ':')
        .take(64)
        .collect();
    let trimmed = out.trim();
    if trimmed.is_empty() { "Lumo PC".into() } else { trimmed.to_string() }
}

/// Windows computer hostname (fallback `"Lumo PC"`).
pub fn pc_hostname() -> String {
    for key in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(val) = std::env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    "Lumo PC".to_string()
}

/// Destination directory: `%USERPROFILE%\Downloads\Lumo Drop`.
pub fn drop_folder() -> PathBuf {
    if let Some(home) = std::env::var_os("USERPROFILE") {
        return PathBuf::from(home).join("Downloads").join("Lumo Drop");
    }
    crate::util::data_dir().join("Lumo Drop")
}

/// Detect the machine's active LAN IPv4 address using a zero-packet UDP route lookup.
pub fn detect_lan_ipv4() -> Option<Ipv4Addr> {
    for target in ["8.8.8.8:80", "1.1.1.1:80", "192.168.1.1:80"] {
        let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else { continue };
        if sock.connect(target).is_err() {
            continue;
        }
        if let Ok(addr) = sock.local_addr() {
            if let IpAddr::V4(ip) = addr.ip() {
                if !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified() {
                    return Some(ip);
                }
            }
        }
    }
    None
}

fn random_bytes(out: &mut [u8]) {
    #[cfg(windows)]
    {
        use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
        let status = unsafe { BCryptGenRandom(None, out, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
        if status.is_ok() {
            return;
        }
    }
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let pid = std::process::id() as u64;
    let ctr = RNG_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut s = (nanos as u64) ^ ((nanos >> 64) as u64).rotate_left(19) ^ pid.rotate_left(31) ^ ctr.rotate_left(7);
    for chunk in out.chunks_mut(8) {
        s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = s;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        let b = z.to_le_bytes();
        let n = chunk.len();
        chunk.copy_from_slice(&b[..n]);
    }
}

fn make_hex(byte_len: usize) -> String {
    let mut bytes = vec![0u8; byte_len];
    random_bytes(&mut bytes);
    let mut out = String::with_capacity(byte_len * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn make_pin() -> String {
    make_hex(3)
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn eq_secret_ci(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x.to_ascii_lowercase() ^ y.to_ascii_lowercase();
    }
    diff == 0
}

/// Extract a query parameter value from a URL path like `/api/upload?t=abc&name=foo%20bar.png`.
pub fn query_param(raw_path: &str, key: &str) -> Option<String> {
    let (_, q) = raw_path.split_once('?')?;
    for pair in q.split('&') {
        let (k, v) = pair.split_once('=')?;
        if k == key {
            return Some(percent_decode_ex(v, true));
        }
    }
    None
}

fn percent_decode_ex(s: &str, plus_as_space: bool) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' if plus_as_space => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[inline]
fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Parse optional `X-Lumo-Batch: <index>/<count>` header.
fn parse_batch_header(raw: &str) -> Option<(u32, u32)> {
    let (a, b) = raw.trim().split_once('/')?;
    let idx = a.trim().parse::<u32>().ok()?;
    let count = b.trim().parse::<u32>().ok()?;
    (idx > 0 && count > 0 && idx <= count).then_some((idx, count))
}

/// Parse optional `X-Lumo-Batch-Bytes: <done_before>/<total_batch>` header.
fn parse_batch_bytes_header(raw: &str) -> Option<(u64, u64)> {
    let (a, b) = raw.trim().split_once('/')?;
    let before = a.trim().parse::<u64>().ok()?;
    let total = b.trim().parse::<u64>().ok()?;
    (total > 0 && before <= total).then_some((before, total))
}

/// Sanitize a filename received from a remote device (strips directory traversal & Win32 illegal chars).
pub fn sanitize_filename(raw: &str) -> String {
    let leaf = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();
    let cleaned: String = leaf
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').trim();
    if trimmed.is_empty() {
        format!("drop-{}.bin", unix_now_secs())
    } else if trimmed.len() > 180 {
        trimmed.chars().take(180).collect()
    } else {
        trimmed.to_string()
    }
}

fn sanitize_device_name(raw: &str) -> String {
    let decoded = percent_decode_ex(raw, false);
    let cleaned: String = decoded
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Android Phone".to_string()
    } else {
        trimmed.to_string()
    }
}

fn unique_dest_path(dir: &Path, clean_name: &str) -> PathBuf {
    let candidate = dir.join(clean_name);
    if !candidate.exists() {
        return candidate;
    }
    let p = Path::new(clean_name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = p.extension().and_then(|s| s.to_str());
    for n in 1..1000u32 {
        let name = match ext {
            Some(e) if !e.is_empty() => format!("{stem} ({n}).{e}"),
            _ => format!("{stem} ({n})"),
        };
        let next = dir.join(name);
        if !next.exists() {
            return next;
        }
    }
    dir.join(clean_name)
}

#[derive(Default)]
struct ReqHeaders {
    content_length: u64,
    chunked: bool,
    expect_continue: bool,
    x_lumo_token: Option<String>,
    x_device_name: Option<String>,
    x_lumo_batch: Option<(u32, u32)>,
    x_lumo_size: Option<u64>,
    x_lumo_batch_bytes: Option<(u64, u64)>,
}

fn handle_conn(
    stream: TcpStream,
    shared: &SharedState,
    on_event: &Arc<dyn Fn(DropEvent) + Send + Sync>,
) -> std::io::Result<()> {
    let mut reader = BufReader::with_capacity(CHUNK_SIZE, stream.try_clone()?);
    let mut req_line = String::new();
    if reader.read_line(&mut req_line)? == 0 {
        return Ok(());
    }
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_target = parts.next().unwrap_or("");
    let route = raw_target.split('?').next().unwrap_or(raw_target);

    let mut hdrs = ReqHeaders::default();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let v = v.trim();
            if k.eq_ignore_ascii_case("content-length") {
                hdrs.content_length = v.parse::<u64>().unwrap_or(0);
            } else if k.eq_ignore_ascii_case("transfer-encoding")
                && v.to_ascii_lowercase().contains("chunked")
            {
                hdrs.chunked = true;
            } else if k.eq_ignore_ascii_case("expect") && v.eq_ignore_ascii_case("100-continue") {
                hdrs.expect_continue = true;
            } else if k.eq_ignore_ascii_case("x-lumo-token") {
                if !v.is_empty() {
                    hdrs.x_lumo_token = Some(v.to_string());
                }
            } else if k.eq_ignore_ascii_case("x-device-name") {
                if !v.is_empty() {
                    hdrs.x_device_name = Some(v.to_string());
                }
            } else if k.eq_ignore_ascii_case("x-lumo-batch") {
                hdrs.x_lumo_batch = parse_batch_header(v);
            } else if k.eq_ignore_ascii_case("x-lumo-size") {
                hdrs.x_lumo_size = v.parse::<u64>().ok().filter(|&n| n > 0);
            } else if k.eq_ignore_ascii_case("x-lumo-batch-bytes") {
                hdrs.x_lumo_batch_bytes = parse_batch_bytes_header(v);
            }
        }
    }

    let query_token = query_param(raw_target, "t");
    let mut writer = stream;

    // 1. One-time pairing: requires active QR session AND matching session_pin.
    if method == "POST" && route == "/api/pair" {
        let valid_pin = query_token
            .as_deref()
            .is_some_and(|t| shared.is_session_pin_valid(t));
        if !valid_pin {
            return send_response(&mut writer, "403 Forbidden", "text/plain; charset=utf-8", b"Pairing closed or invalid PIN");
        }
        let body = if hdrs.content_length > 0 {
            let cap = (hdrs.content_length as usize).min(MAX_PAIR_BODY_BYTES);
            let mut buf = vec![0u8; cap];
            let _ = reader.read_exact(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        } else {
            String::new()
        };
        let raw_name = hdrs
            .x_device_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                let b = body.trim();
                (!b.is_empty()).then_some(b)
            })
            .unwrap_or("Android Phone");
        let name = sanitize_device_name(raw_name);
        let phone = PairedPhone {
            id: make_hex(8),
            name,
            token: make_hex(16),
            added_at: unix_now_secs(),
        };
        // Activate token immediately so follow-up requests succeed before the UI thread processes the event.
        shared.add_paired_token(&phone.token);
        on_event(DropEvent::Paired(phone.clone()));

        let (_, apk_path, _) = resolve_apk_meta(shared);
        let resp = serde_json::json!({
            "ok": true,
            "pc_id": shared.pc_id,
            "pc_name": shared.pc_name,
            "token": phone.token,
            "port": shared.tcp_port,
            "udp_port": if shared.udp_port > 0 { shared.udp_port } else { UDP_DISCOVERY_PORT },
            "apk_version_code": DROP_APK_VERSION_CODE,
            "apk_version_name": DROP_APK_VERSION_NAME,
            "apk_path": apk_path,
        })
        .to_string();
        return send_response(&mut writer, "200 OK", "application/json", resp.as_bytes());
    }

    // 2. Web PWA routes: require QR session open AND matching session_pin.
    if method == "GET" && (route == "/" || route == "/manifest.json") {
        let valid_pin = query_token
            .as_deref()
            .is_some_and(|t| shared.is_session_pin_valid(t));
        if !valid_pin {
            return send_response(&mut writer, "403 Forbidden", "text/plain; charset=utf-8", b"Invalid or expired session token");
        }
        let pin = shared.active_pin();
        return if route == "/" {
            let lan_ip = shared.active_lan_ip();
            let (apk_fname, apk_path, _) = resolve_apk_meta(shared);
            let html = mobile_html(&pin, &lan_ip, shared.tcp_port, &shared.pc_name, &apk_fname, &apk_path);
            send_response(&mut writer, "200 OK", "text/html; charset=utf-8", html.as_bytes())
        } else {
            let m = manifest_json(&pin);
            send_response(&mut writer, "200 OK", "application/manifest+json; charset=utf-8", m.as_bytes())
        };
    }

    // 3. All transfer/API routes (and APK download) require paired token OR session_pin while qr_open.
    if !shared.is_transfer_authorized(hdrs.x_lumo_token.as_deref(), query_token.as_deref()) {
        if hdrs.x_lumo_token.is_some() {
            return send_response(
                &mut writer,
                "401 Unauthorized",
                "application/json",
                br#"{"ok":false,"error":"unpaired"}"#,
            );
        }
        return send_response(&mut writer, "403 Forbidden", "text/plain; charset=utf-8", b"Invalid or expired session token");
    }

    match (method, route) {
        ("GET", p) if p == "/download/lumo-drop.apk" || (p.starts_with("/download/drop-") && p.ends_with(".apk")) => {
            serve_apk(&mut writer, shared)
        }
        ("GET", "/api/ping") => {
            let (_, apk_path, _) = resolve_apk_meta(shared);
            let json = serde_json::json!({
                "ok": true,
                "pc_id": shared.pc_id,
                "pc_name": shared.pc_name,
                "port": shared.tcp_port,
                "apk_version_code": DROP_APK_VERSION_CODE,
                "apk_version_name": DROP_APK_VERSION_NAME,
                "apk_path": apk_path,
            })
            .to_string();
            send_response(&mut writer, "200 OK", "application/json", json.as_bytes())
        }
        ("PUT", "/api/upload") => {
            if hdrs.expect_continue {
                writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
                writer.flush()?;
            }
            let raw_name = query_param(raw_target, "name").unwrap_or_else(|| "file.bin".into());
            let clean_name = sanitize_filename(&raw_name);
            let dir = drop_folder();
            fs::create_dir_all(&dir)?;
            let dest = unique_dest_path(&dir, &clean_name);
            let final_name = dest
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&clean_name)
                .to_string();

            let raw_file = File::create(&dest)?;
            let mut file = BufWriter::with_capacity(FILE_BUF_SIZE, raw_file);
            let mut buf = vec![0u8; CHUNK_SIZE];
            let mut done: u64 = 0;
            let file_total = if hdrs.chunked {
                hdrs.x_lumo_size.unwrap_or(0)
            } else {
                hdrs.content_length
            };
            let (base_done, progress_total) = match hdrs.x_lumo_batch_bytes {
                Some((before, batch_total)) if batch_total > 0 => (before, batch_total),
                _ => (0, file_total),
            };
            let progress_cap = |raw: u64| -> u64 {
                if progress_total > 0 {
                    raw.min(progress_total.saturating_sub(progress_total / 100))
                } else {
                    raw
                }
            };
            let mut last_pct: u64 = (base_done * 100).checked_div(progress_total).unwrap_or(0);
            let mut last_emit = Instant::now() - Duration::from_secs(1);

            on_event(DropEvent::Incoming {
                name: final_name.clone(),
                done: progress_cap(base_done),
                total: progress_total,
                batch: hdrs.x_lumo_batch,
            });

            let mut aborted = false;
            if hdrs.chunked {
                loop {
                    let mut size_line = String::new();
                    match reader.read_line(&mut size_line) {
                        Ok(0) | Err(_) => {
                            aborted = true;
                            break;
                        }
                        Ok(_) => {}
                    }
                    let hex_part = size_line.split(';').next().unwrap_or("").trim();
                    let Ok(chunk_len) = usize::from_str_radix(hex_part, 16) else {
                        aborted = true;
                        break;
                    };
                    if chunk_len == 0 {
                        // Consume trailing headers up to empty CRLF line.
                        let mut trailer = String::new();
                        let mut saw_end = false;
                        while reader.read_line(&mut trailer).is_ok_and(|n| n > 0) {
                            if trailer.trim().is_empty() {
                                saw_end = true;
                                break;
                            }
                            trailer.clear();
                        }
                        if !saw_end {
                            aborted = true;
                        }
                        break;
                    }
                    let mut left = chunk_len;
                    while left > 0 {
                        let want = left.min(buf.len());
                        match reader.read(&mut buf[..want]) {
                            Ok(0) | Err(_) => {
                                aborted = true;
                                break;
                            }
                            Ok(n) => {
                                file.write_all(&buf[..n])?;
                                done += n as u64;
                                left -= n;
                                let cur = base_done.saturating_add(done);
                                let pct = (cur * 100).checked_div(progress_total).unwrap_or(0);
                                if (progress_total > 0 && pct >= last_pct + 2)
                                    || last_emit.elapsed() >= Duration::from_millis(60)
                                {
                                    last_pct = pct;
                                    last_emit = Instant::now();
                                    on_event(DropEvent::Incoming {
                                        name: final_name.clone(),
                                        done: progress_cap(cur),
                                        total: progress_total,
                                        batch: hdrs.x_lumo_batch,
                                    });
                                }
                            }
                        }
                    }
                    if aborted {
                        break;
                    }
                    // Consume trailing CRLF after chunk payload.
                    let mut crlf = String::new();
                    match reader.read_line(&mut crlf) {
                        Ok(0) | Err(_) => {
                            aborted = true;
                            break;
                        }
                        Ok(_) => {}
                    }
                }
            } else {
                let mut remaining = hdrs.content_length;
                while remaining > 0 {
                    let want = (remaining as usize).min(buf.len());
                    match reader.read(&mut buf[..want]) {
                        Ok(0) | Err(_) => {
                            aborted = true;
                            break;
                        }
                        Ok(n) => {
                            file.write_all(&buf[..n])?;
                            done += n as u64;
                            remaining -= n as u64;
                            let cur = base_done.saturating_add(done);
                            let pct = (cur * 100).checked_div(progress_total).unwrap_or(0);
                            if (progress_total > 0 && pct >= last_pct + 2)
                                || last_emit.elapsed() >= Duration::from_millis(60)
                            {
                                last_pct = pct;
                                last_emit = Instant::now();
                                on_event(DropEvent::Incoming {
                                    name: final_name.clone(),
                                    done: progress_cap(cur),
                                    total: progress_total,
                                    batch: hdrs.x_lumo_batch,
                                });
                            }
                        }
                    }
                }
                if done < hdrs.content_length {
                    aborted = true;
                }
            }

            if aborted {
                drop(file);
                let _ = fs::remove_file(&dest);
                on_event(DropEvent::Canceled { name: final_name });
                return Ok(());
            }

            file.flush()?;
            drop(file);

            on_event(DropEvent::Received { path: dest, name: final_name.clone(), size: done });
            let ok = serde_json::json!({ "ok": true, "name": final_name, "size": done }).to_string();
            send_response(&mut writer, "200 OK", "application/json", ok.as_bytes())
        }
        ("POST", "/api/text") => {
            if hdrs.expect_continue {
                writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
                writer.flush()?;
            }
            let cap = (hdrs.content_length as usize).min(MAX_TEXT_BYTES);
            let mut body = vec![0u8; cap];
            if cap > 0 {
                reader.read_exact(&mut body).or_else(|_| -> std::io::Result<()> {
                    let mut rest = Vec::new();
                    reader.take(MAX_TEXT_BYTES as u64).read_to_end(&mut rest)?;
                    body = rest;
                    Ok(())
                })?;
            }
            let text = String::from_utf8_lossy(&body).trim().to_string();
            if !text.is_empty() {
                on_event(DropEvent::TextReceived(text));
            }
            send_response(&mut writer, "200 OK", "application/json", br#"{"ok":true}"#)
        }
        ("GET", "/api/clipboard") => {
            let text = crate::clipboard::read(0)
                .and_then(|c| match c {
                    crate::clipboard::Clip::Text(s) => Some(s),
                    _ => None,
                })
                .unwrap_or_default();
            let json = serde_json::json!({ "text": text }).to_string();
            send_response(&mut writer, "200 OK", "application/json; charset=utf-8", json.as_bytes())
        }
        ("GET", "/api/shelf") | ("GET", "/api/files") => {
            let list: Vec<_> = shared
                .shelf
                .lock()
                .map(|g| {
                    g.iter()
                        .map(|f| serde_json::json!({ "id": f.id, "name": f.name, "size": f.size }))
                        .collect()
                })
                .unwrap_or_default();
            let json = serde_json::Value::Array(list).to_string();
            send_response(&mut writer, "200 OK", "application/json; charset=utf-8", json.as_bytes())
        }
        ("GET", "/api/download") => {
            let id = query_param(raw_target, "id").and_then(|s| s.parse::<u64>().ok());
            serve_shelf_file(&mut writer, shared, id)
        }
        ("GET", p) if p.starts_with("/api/download/") => {
            let id = p.trim_start_matches("/api/download/").parse::<u64>().ok();
            serve_shelf_file(&mut writer, shared, id)
        }
        ("GET", p) if p.starts_with("/api/shelf/") => {
            let id = p.trim_start_matches("/api/shelf/").parse::<u64>().ok();
            serve_shelf_file(&mut writer, shared, id)
        }
        _ => send_response(&mut writer, "404 Not Found", "text/plain", b"Not found"),
    }
}

fn find_apk_path(shared: &SharedState) -> Option<PathBuf> {
    if let Some(ref ov) = shared.apk_override {
        return ov.clone().filter(|p| p.is_file());
    }
    let mut candidates = Vec::with_capacity(2);
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("lumo-drop.apk"));
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join("Lumo").join("lumo-drop.apk"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn hash6_of_file(path: &Path) -> Option<String> {
    let mut f = File::open(path).ok()?;
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        for &b in &buf[..n] {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    Some(format!("{:06x}", (h ^ (h >> 24)) & 0x00FF_FFFF))
}

fn resolve_apk_meta(shared: &SharedState) -> (String, String, String) {
    if let Some(apk_path) = find_apk_path(shared) {
        if let Ok(meta) = fs::metadata(&apk_path) {
            let len = meta.len();
            let mtime = meta.modified().ok();
            if let Ok(cache) = shared.apk_cache.lock() {
                if let Some(ref c) = *cache {
                    if c.path == apk_path && c.len == len && c.mtime == mtime {
                        return (c.filename.clone(), c.download_path.clone(), c.hash6.clone());
                    }
                }
            }
            if let Some(hash6) = hash6_of_file(&apk_path) {
                let filename = format!("drop-v{DROP_APK_VERSION_NAME}-{hash6}.apk");
                let download_path = format!("/download/{filename}");
                if let Ok(mut cache) = shared.apk_cache.lock() {
                    *cache = Some(CachedApkMeta {
                        path: apk_path,
                        len,
                        mtime,
                        filename: filename.clone(),
                        download_path: download_path.clone(),
                        hash6: hash6.clone(),
                    });
                }
                return (filename, download_path, hash6);
            }
        }
    }
    let (fname, path) = apk_download_filename_and_path(DROP_APK_VERSION_NAME.as_bytes());
    let hash6 = fname
        .trim_end_matches(".apk")
        .rsplit('-')
        .next()
        .unwrap_or("000000")
        .to_string();
    (fname, path, hash6)
}

fn serve_apk(writer: &mut TcpStream, shared: &SharedState) -> std::io::Result<()> {
    let Some(apk_path) = find_apk_path(shared) else {
        let hdr = format!(
            "HTTP/1.1 302 Found\r\nLocation: {APK_FALLBACK_URL}\r\nContent-Length: 0\r\nCache-Control: no-store, no-cache, must-revalidate\r\nConnection: close\r\n\r\n"
        );
        writer.write_all(hdr.as_bytes())?;
        return writer.flush();
    };
    let Ok(mut f) = File::open(&apk_path) else {
        let hdr = format!(
            "HTTP/1.1 302 Found\r\nLocation: {APK_FALLBACK_URL}\r\nContent-Length: 0\r\nCache-Control: no-store, no-cache, must-revalidate\r\nConnection: close\r\n\r\n"
        );
        writer.write_all(hdr.as_bytes())?;
        return writer.flush();
    };
    let (fname, _, hash6) = resolve_apk_meta(shared);
    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
    let hdr = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.android.package-archive\r\nContent-Length: {size}\r\nContent-Disposition: attachment; filename=\"{fname}\"\r\nCache-Control: no-store, no-cache, must-revalidate\r\nETag: \"{hash6}\"\r\nConnection: close\r\n\r\n"
    );
    writer.write_all(hdr.as_bytes())?;
    let mut buf = vec![0u8; CHUNK_SIZE];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
    }
    writer.flush()
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn serve_shelf_file(writer: &mut TcpStream, shared: &SharedState, id: Option<u64>) -> std::io::Result<()> {
    let found = id.and_then(|id| shared.shelf.lock().ok()?.iter().find(|f| f.id == id).cloned());
    let Some(sf) = found else {
        return send_response(writer, "404 Not Found", "text/plain", b"File not found");
    };
    let Ok(mut f) = File::open(&sf.path) else {
        return send_response(writer, "404 Not Found", "text/plain", b"Could not open file");
    };
    let size = f.metadata().map(|m| m.len()).unwrap_or(sf.size);
    let safe = sf.name.replace(['"', '\r', '\n'], "_");
    let hdr = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {size}\r\nContent-Disposition: attachment; filename=\"{safe}\"\r\nConnection: close\r\n\r\n"
    );
    writer.write_all(hdr.as_bytes())?;
    let mut buf = vec![0u8; CHUNK_SIZE];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
    }
    writer.flush()
}

fn send_response(writer: &mut TcpStream, status: &str, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    let hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    writer.write_all(hdr.as_bytes())?;
    writer.write_all(body)?;
    writer.flush()
}

fn manifest_json(pin: &str) -> String {
    serde_json::json!({
        "name": "Drop",
        "short_name": "Drop",
        "display": "standalone",
        "start_url": format!("/?t={pin}"),
        "background_color": "#000000",
        "theme_color": "#000000",
        "icons": [{
            "src": "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 96 96'><rect width='96' height='96' rx='24' fill='%23000000'/><path d='M48 60V34M37 45l11-11 11 11' stroke='%23fff' stroke-width='5.5' stroke-linecap='round' stroke-linejoin='round' fill='none'/><rect x='30' y='66' width='36' height='6' rx='3' fill='%23fff'/></svg>",
            "sizes": "96x96",
            "type": "image/svg+xml"
        }]
    })
    .to_string()
}

fn mobile_html(pin: &str, lan_ip: &str, port: u16, pc_name: &str, apk_fname: &str, apk_path: &str) -> String {
    let pc_esc = html_escape(pc_name);
    let apk_url = format!("{apk_path}?t={pin}");
    let intent_url = format!(
        "intent://pair?host={lan_ip}&port={port}&t={pin}#Intent;scheme=lumodrop;package=com.lumo.drop;end"
    );
    format!(
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
<meta name="theme-color" content="#000000">
<link rel="manifest" href="/manifest.json?t={pin}">
<title>Drop</title>
<style>
:root{{--bg:#000000;--card:#0d0d0d;--line:rgba(255,255,255,.12);--text:#ffffff;--dim:#a3a3a3;--acc:#ffffff;--ok:#34d399}}
*{{box-sizing:border-box;-webkit-tap-highlight-color:transparent}}
body{{margin:0;padding:20px 16px 36px;background:var(--bg);color:var(--text);font-family:system-ui,-apple-system,sans-serif;max-width:480px;margin:0 auto}}
.hdr{{display:flex;align-items:center;gap:12px;margin-bottom:18px}}
.logo{{width:42px;height:42px;border-radius:14px;background:#141414;border:1px solid var(--line);display:grid;place-items:center;color:var(--text);font-weight:800;font-size:18px}}
h1{{font-size:21px;margin:0;font-weight:750}}
.sub{{font-size:12.5px;color:var(--dim);margin-top:2px}}
.card{{background:var(--card);border:1px solid var(--line);border-radius:20px;padding:16px;margin-bottom:12px}}
.hero{{border-color:rgba(255,255,255,.18);background:#0d0d0d}}
.cta{{display:flex;align-items:center;justify-content:center;width:100%;padding:14px 18px;border-radius:14px;background:var(--acc);color:#000000;font-size:15.5px;font-weight:800;text-decoration:none;border:0;cursor:pointer}}
.cta2{{display:flex;align-items:center;justify-content:center;width:100%;padding:11px 16px;border-radius:13px;background:rgba(255,255,255,.08);border:1px solid var(--line);color:var(--text);font-size:13.5px;font-weight:700;text-decoration:none;margin-top:8px}}
.steps{{margin:14px 0 0;padding:0;list-style:none;display:grid;gap:8px}}
.steps li{{display:flex;align-items:center;gap:10px;font-size:13.5px;color:var(--text);background:rgba(255,255,255,.04);border:1px solid var(--line);border-radius:12px;padding:10px 12px}}
.num{{width:22px;height:22px;border-radius:99px;background:rgba(255,255,255,.14);color:var(--text);font-size:12px;font-weight:800;display:grid;place-items:center;flex:0 0 22px}}
details.web summary{{list-style:none;cursor:pointer;font-size:13.5px;font-weight:700;color:var(--dim);padding:4px 0;display:flex;align-items:center;justify-content:space-between}}
details.web summary::-webkit-details-marker{{display:none}}
details.web summary::after{{content:"▾";font-size:12px}}
details.web[open] summary::after{{content:"▴"}}
details.web[open] summary{{color:var(--text);margin-bottom:12px}}
.drop{{display:flex;flex-direction:column;align-items:center;justify-content:center;gap:8px;padding:24px 16px;border:1.5px dashed rgba(255,255,255,.28);border-radius:16px;background:rgba(255,255,255,.04);cursor:pointer;text-align:center;margin-bottom:12px}}
.drop strong{{font-size:15.5px}}
.drop span{{font-size:12.5px;color:var(--dim)}}
input[type=file]{{display:none}}
.prog{{display:none;margin:10px 0 12px}}
.bar{{height:9px;border-radius:99px;background:rgba(255,255,255,.09);overflow:hidden}}
.fill{{height:100%;width:0;border-radius:99px;background:var(--acc);transition:width .08s linear}}
.meta{{display:flex;justify-content:space-between;font-size:12px;color:var(--dim);margin-top:6px}}
.row{{display:flex;gap:8px}}
input[type=text]{{flex:1;background:rgba(255,255,255,.06);border:1px solid var(--line);border-radius:13px;padding:11px 13px;color:var(--text);font-size:14px;outline:none}}
button,.btn{{background:var(--acc);color:#000000;border:0;border-radius:13px;padding:11px 16px;font-weight:700;font-size:14px;cursor:pointer;text-decoration:none;display:inline-flex;align-items:center;justify-content:center}}
.btn2{{background:rgba(255,255,255,.09);color:var(--text);width:100%;margin-top:8px}}
.item{{display:flex;align-items:center;justify-content:space-between;gap:10px;padding:10px 0;border-bottom:1px solid var(--line)}}
.item:last-child{{border-bottom:0}}
.iname{{font-size:14px;font-weight:600;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}
.isize{{font-size:11.5px;color:var(--dim)}}
.toast{{position:fixed;left:16px;right:16px;bottom:18px;max-width:448px;margin:0 auto;padding:12px 16px;border-radius:14px;background:var(--ok);color:#052e1b;font-weight:700;font-size:14px;text-align:center;opacity:0;transform:translateY(14px);transition:.22s ease;pointer-events:none}}
.toast.on{{opacity:1;transform:translateY(0)}}
h2{{font-size:12.5px;text-transform:uppercase;letter-spacing:.05em;color:var(--dim);margin:14px 0 8px}}
</style>
</head>
<body>
<div class="hdr"><div class="logo">↑</div><div><h1>Drop</h1><div class="sub">Direct Wi-Fi setup for {pc_esc} · Zero cloud</div></div></div>
<div class="card hero">
  <a class="cta" id="dlApk" href="{apk_url}" download="{apk_fname}">Install Drop (2 MB)</a>
  <ul class="steps">
    <li><span class="num">1</span><span>Tap downloaded APK → Install</span></li>
    <li><span class="num">2</span><span>Open once — pairs automatically with <strong>{pc_esc}</strong></span></li>
  </ul>
  <a class="cta2" href="{intent_url}">Already installed? Pair now</a>
</div>
<div class="card">
  <details class="web">
    <summary>Or send files in browser</summary>
    <label class="drop" for="pick">
      <strong>Send photos, videos or files</strong>
      <span>Tap to pick one or multiple items at full Wi-Fi speed</span>
    </label>
    <input id="pick" type="file" multiple>
    <div class="prog" id="prog">
      <div class="bar"><div class="fill" id="fill"></div></div>
      <div class="meta"><span id="pname">Sending…</span><span id="ppct">0%</span></div>
    </div>
    <h2>Send text or link to PC</h2>
    <div class="row">
      <input id="txt" type="text" placeholder="Paste link or message…">
      <button id="sendTxt">Send</button>
    </div>
    <button class="btn2" id="getClip">Copy PC clipboard</button>
    <h2>From this PC (File Shelf)</h2>
    <div id="shelf"><div class="isize">Loading…</div></div>
  </details>
</div>
<div class="toast" id="toast"></div>
<script>
const T="{pin}";
setTimeout(()=>{{const a=document.createElement("a");a.href="{apk_url}";a.download="{apk_fname}";document.body.appendChild(a);a.click();a.remove()}},250);
const toast=m=>{{const e=document.getElementById("toast");e.textContent=m;e.classList.add("on");setTimeout(()=>e.classList.remove("on"),2400)}};
const fmt=n=>n>1e6?(n/1048576).toFixed(1)+" MB":n>1e3?Math.round(n/1024)+" KB":n+" B";
async function uploadOne(f){{
  return new Promise((res,rej)=>{{
    const x=new XMLHttpRequest();
    x.open("PUT","/api/upload?t="+encodeURIComponent(T)+"&name="+encodeURIComponent(f.name));
    const p=document.getElementById("prog"),fill=document.getElementById("fill"),pn=document.getElementById("pname"),pp=document.getElementById("ppct");
    p.style.display="block";pn.textContent=f.name;fill.style.width="0%";pp.textContent="0%";
    const t0=Date.now();
    x.upload.onprogress=e=>{{if(!e.lengthComputable)return;const pct=Math.round(e.loaded*100/e.total);const mb=(e.loaded/1048576)/Math.max((Date.now()-t0)/1000,.05);fill.style.width=pct+"%";pp.textContent=pct+"% · "+mb.toFixed(1)+" MB/s"}};
    x.onload=()=>x.status===200?res():rej();
    x.onerror=()=>rej();
    x.send(f);
  }});
}}
document.getElementById("pick").addEventListener("change",async e=>{{
  const files=[...e.target.files];if(!files.length)return;
  for(const f of files){{try{{await uploadOne(f)}}catch{{toast("Transfer failed");return}}}}
  toast(files.length===1?"Sent to PC":`Sent ${{files.length}} files to PC`);
  document.getElementById("fill").style.width="100%";
  setTimeout(()=>{{document.getElementById("prog").style.display="none";loadShelf()}},900);
  e.target.value="";
}});
document.getElementById("sendTxt").addEventListener("click",async()=>{{
  const el=document.getElementById("txt"),v=el.value.trim();if(!v)return;
  await fetch("/api/text?t="+encodeURIComponent(T),{{method:"POST",body:v}});
  el.value="";toast("Copied to PC clipboard");
}});
document.getElementById("getClip").addEventListener("click",async()=>{{
  const r=await fetch("/api/clipboard?t="+encodeURIComponent(T));const j=await r.json();
  if(!j.text){{toast("PC clipboard is empty");return}}
  try{{await navigator.clipboard.writeText(j.text);toast("Copied from PC")}}catch{{prompt("PC Clipboard:",j.text)}}
}});
async function loadShelf(){{
  const el=document.getElementById("shelf");
  try{{
    const r=await fetch("/api/shelf?t="+encodeURIComponent(T));const list=await r.json();
    if(!list.length){{el.innerHTML='<div class="isize">No files on your PC File Shelf yet</div>';return}}
    el.innerHTML=list.map(f=>`<div class="item"><div style="min-width:0"><div class="iname">${{f.name.replace(/</g,"&lt;")}}</div><div class="isize">${{fmt(f.size)}}</div></div><a class="btn" href="/api/shelf/${{f.id}}?t=${{encodeURIComponent(T)}}">Save</a></div>`).join("");
  }}catch{{el.innerHTML='<div class="isize">Disconnected</div>'}}
}}
loadShelf();
</script>
</body>
</html>"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn http_req(port: u16, method: &str, target: &str, headers: &[(&str, &str)], body: &[u8]) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut raw = format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
        for (k, v) in headers {
            raw.push_str(&format!("{k}: {v}\r\n"));
        }
        if !body.is_empty() || method == "POST" || method == "PUT" {
            raw.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        raw.push_str("\r\n");
        s.write_all(raw.as_bytes()).unwrap();
        if !body.is_empty() {
            s.write_all(body).unwrap();
        }
        s.flush().unwrap();

        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        let (head, resp_body) = resp.split_once("\r\n\r\n").unwrap_or((&resp, ""));
        let status = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse::<u16>().ok())
            .unwrap_or(0);
        (status, resp_body.to_string())
    }

    #[test]
    fn sanitizes_traversal_and_invalid_windows_names() {
        assert_eq!(sanitize_filename("../../evil/secret.png"), "secret.png");
        assert_eq!(sanitize_filename(r"C:\tmp\my:bad*file?.jpg"), "my_bad_file_.jpg");
        assert!(sanitize_filename("...").starts_with("drop-"));
    }

    #[test]
    fn parses_query_params_and_headers() {
        let p = "/api/upload?t=a9f3c2&name=my%20photo+1.jpg";
        assert_eq!(query_param(p, "t").as_deref(), Some("a9f3c2"));
        assert_eq!(query_param(p, "name").as_deref(), Some("my photo 1.jpg"));
        assert_eq!(sanitize_device_name("Galaxy%20S24+"), "Galaxy S24+");
        assert_eq!(parse_batch_header("2/5"), Some((2, 5)));
        assert_eq!(parse_batch_header("6/5"), None);
    }

    #[test]
    fn pairing_auth_ping_and_udp_discovery_round_trip() {
        let events: Arc<Mutex<Vec<DropEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let ev_sink = events.clone();
        let mut srv = DropServer::start_with_options(
            DropServerOptions {
                pc_id: "0123456789abcdef".into(),
                tcp_port: 0,
                udp_port: 0,
                paired_tokens: Vec::new(),
                qr_open: true,
                require_lan_ip: false,
                apk_override: Some(None),
            },
            Arc::new(move |ev| {
                ev_sink.lock().unwrap().push(ev);
            }),
        )
        .expect("start server");

        let port = srv.port;
        let udp_port = srv.udp_port;
        let pin = srv.pin.clone();
        assert!(udp_port > 0);

        // 1. Unauthenticated ping and wrong-pin pair fail.
        assert_eq!(http_req(port, "GET", "/api/ping", &[], b"").0, 403);
        assert_eq!(http_req(port, "POST", "/api/pair?t=wrong0", &[], b"").0, 403);

        // 2. Pair with valid session_pin and X-Device-Name header preserving `+`.
        let (code, body) = http_req(
            port,
            "POST",
            &format!("/api/pair?t={pin}"),
            &[("X-Device-Name", "Galaxy%20S24+")],
            b"",
        );
        assert_eq!(code, 200);
        let j: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(j["ok"], true);
        assert_eq!(j["pc_id"], "0123456789abcdef");
        assert_eq!(j["port"], port);
        assert_eq!(j["udp_port"], udp_port);
        let token = j["token"].as_str().unwrap().to_string();
        assert_eq!(token.len(), 32);

        // Verify Paired event was emitted.
        {
            let evs = events.lock().unwrap();
            assert!(evs.iter().any(|e| matches!(e, DropEvent::Paired(p) if p.name == "Galaxy S24+" && p.token == token)));
        }

        // 3. Ping succeeds with X-Lumo-Token, ?t=<token>, or ?t=<pin> while qr_open=true.
        for (target, hdrs) in [
            ("/api/ping", vec![("X-Lumo-Token", token.as_str())]),
            (&format!("/api/ping?t={token}"), vec![]),
            (&format!("/api/ping?t={pin}"), vec![]),
        ] {
            let (st, b) = http_req(port, "GET", target, &hdrs, b"");
            assert_eq!(st, 200, "target={target}");
            let pj: serde_json::Value = serde_json::from_str(&b).unwrap();
            assert_eq!(pj["ok"], true);
            assert_eq!(pj["pc_id"], "0123456789abcdef");
            assert_eq!(pj["port"], port);
            assert_eq!(pj["apk_version_code"], DROP_APK_VERSION_CODE);
            assert_eq!(pj["apk_version_name"], DROP_APK_VERSION_NAME);
            assert!(pj["apk_path"].as_str().unwrap().starts_with(&format!("/download/drop-v{DROP_APK_VERSION_NAME}-")));
        }
        let (bad_code, bad_body) = http_req(port, "GET", "/api/ping", &[("X-Lumo-Token", "deadbeef")], b"");
        assert_eq!(bad_code, 401);
        assert!(bad_body.contains("\"unpaired\""));

        // 4. UDP discovery: specific pc_id ALWAYS returns 4 fields (never leaks pin);
        // '*' returns 5 fields (including session_pin) while qr_open=true!
        let cli = UdpSocket::bind("127.0.0.1:0").unwrap();
        cli.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
        let mut buf = [0u8; 256];
        cli.send_to(b"LUMO_DISCOVER:0123456789abcdef", ("127.0.0.1", udp_port)).unwrap();
        let (n, _) = cli.recv_from(&mut buf).unwrap();
        let reply = std::str::from_utf8(&buf[..n]).unwrap();
        let parts4: Vec<&str> = reply.split(':').collect();
        assert_eq!(parts4.len(), 4, "specific pc_id reply must have exactly 4 fields: {reply}");
        assert_eq!(parts4[0], "LUMO_HERE");
        assert_eq!(parts4[1], "0123456789abcdef");
        assert_eq!(parts4[2], port.to_string());
        assert!(!reply.contains(&pin), "specific pc_id reply must never leak session_pin");

        cli.send_to(b"LUMO_DISCOVER:*", ("127.0.0.1", udp_port)).unwrap();
        let (n, _) = cli.recv_from(&mut buf).unwrap();
        let reply5 = std::str::from_utf8(&buf[..n]).unwrap();
        let parts5: Vec<&str> = reply5.split(':').collect();
        assert_eq!(parts5.len(), 5, "wildcard reply while qr_open=true must have 5 fields: {reply5}");
        assert_eq!(parts5[0], "LUMO_HERE");
        assert_eq!(parts5[1], "0123456789abcdef");
        assert_eq!(parts5[2], port.to_string());
        assert_eq!(parts5[4], pin);

        // 4b. Landing page & APK 302 fallback when no local APK exists.
        let (st, html) = http_req(port, "GET", &format!("/?t={pin}"), &[], b"");
        assert_eq!(st, 200);
        assert!(html.contains(&format!("/download/drop-v{DROP_APK_VERSION_NAME}-")));
        assert!(html.contains("Install Drop (2 MB)"));
        assert!(html.contains("intent://pair?host="));
        assert!(html.contains("Or send files in browser"));

        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        s.write_all(format!("GET /download/lumo-drop.apk?t={pin} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
        let mut raw_resp = String::new();
        s.read_to_string(&mut raw_resp).unwrap();
        assert!(raw_resp.starts_with("HTTP/1.1 302 Found"));
        assert!(raw_resp.contains(&format!("Location: {APK_FALLBACK_URL}")));

        // 5. Close QR pairing -> session_pin & web routes & wildcard discovery rejected, paired token STILL works!
        srv.set_qr_open(false).unwrap();
        assert_eq!(http_req(port, "GET", &format!("/?t={pin}"), &[], b"").0, 403);
        assert_eq!(http_req(port, "GET", &format!("/api/ping?t={pin}"), &[], b"").0, 403);
        assert_eq!(http_req(port, "POST", &format!("/api/pair?t={pin}"), &[], b"").0, 403);
        assert_eq!(http_req(port, "GET", "/api/ping", &[("X-Lumo-Token", token.as_str())], b"").0, 200);
        assert_eq!(http_req(port, "GET", "/api/files", &[("X-Lumo-Token", token.as_str())], b"").0, 200);
        assert_eq!(http_req(port, "POST", "/api/text", &[("X-Lumo-Token", token.as_str())], b"hello lumo").0, 200);

        // Wildcard UDP must stay silent when qr_open=false.
        cli.set_read_timeout(Some(Duration::from_millis(120))).unwrap();
        cli.send_to(b"LUMO_DISCOVER:*", ("127.0.0.1", udp_port)).unwrap();
        assert!(cli.recv_from(&mut buf).is_err());

        // Specific pc_id UDP still answers with 4 fields when qr_open=false.
        cli.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
        cli.send_to(b"LUMO_DISCOVER:0123456789abcdef", ("127.0.0.1", udp_port)).unwrap();
        let (n, _) = cli.recv_from(&mut buf).unwrap();
        let closed_reply = std::str::from_utf8(&buf[..n]).unwrap();
        assert_eq!(closed_reply.split(':').count(), 4);
        assert!(closed_reply.starts_with(&format!("LUMO_HERE:0123456789abcdef:{port}:")));

        // Revoking paired tokens returns 401 Unauthorized with {"ok":false,"error":"unpaired"} immediately.
        srv.set_paired_tokens(Vec::new());
        let (rev_code, rev_body) = http_req(port, "GET", "/api/ping", &[("X-Lumo-Token", token.as_str())], b"");
        assert_eq!(rev_code, 401);
        let rev_json: serde_json::Value = serde_json::from_str(&rev_body).unwrap();
        assert_eq!(rev_json["ok"], false);
        assert_eq!(rev_json["error"], "unpaired");

        // Missing X-Lumo-Token still returns 403 Forbidden.
        assert_eq!(http_req(port, "GET", "/api/ping", &[], b"").0, 403);

        // Clean immediate stop of both blocking threads.
        let t0 = Instant::now();
        srv.stop();
        assert!(t0.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn pair_accepts_body_device_name_and_fallback() {
        let mut srv = DropServer::start_with_options(
            DropServerOptions {
                pc_id: "fedcba9876543210".into(),
                tcp_port: 0,
                udp_port: 0,
                paired_tokens: Vec::new(),
                qr_open: true,
                require_lan_ip: false,
                apk_override: Some(None),
            },
            Arc::new(|_| {}),
        )
        .expect("start server");

        let (code, body) = http_req(
            srv.port,
            "POST",
            &format!("/api/pair?t={}", srv.pin),
            &[],
            b"Pixel 9 Pro",
        );
        assert_eq!(code, 200);
        let j: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(j["ok"], true);
        assert_eq!(j["pc_id"], "fedcba9876543210");
        srv.stop();
    }

    #[test]
    fn streams_local_apk_when_present_and_enforces_auth() {
        let tmp_dir = std::env::temp_dir().join(format!("lumo-drop-apk-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&tmp_dir);
        let apk_path = tmp_dir.join("lumo-drop.apk");
        let fake_apk: Vec<u8> = (0..150_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(&apk_path, &fake_apk).unwrap();

        let paired_tok = "0123456789abcdef0123456789abcdef".to_string();
        let mut srv = DropServer::start_with_options(
            DropServerOptions {
                pc_id: "1122334455667788".into(),
                tcp_port: 0,
                udp_port: 0,
                paired_tokens: vec![paired_tok.clone()],
                qr_open: true,
                require_lan_ip: false,
                apk_override: Some(Some(apk_path.clone())),
            },
            Arc::new(|_| {}),
        )
        .expect("start server");

        let (expected_fname, expected_path) = apk_download_filename_and_path(&fake_apk);
        assert!(expected_fname.starts_with(&format!("drop-v{DROP_APK_VERSION_NAME}-")));
        assert!(expected_fname.ends_with(".apk"));
        assert_eq!(expected_path, format!("/download/{expected_fname}"));
        let expected_hash6 = expected_fname.trim_end_matches(".apk").rsplit('-').next().unwrap();

        // /api/ping exposes versioned apk metadata matching the local APK bytes.
        let (pc, pb) = http_req(srv.port, "GET", "/api/ping", &[("X-Lumo-Token", paired_tok.as_str())], b"");
        assert_eq!(pc, 200);
        let pj: serde_json::Value = serde_json::from_str(&pb).unwrap();
        assert_eq!(pj["apk_version_code"], DROP_APK_VERSION_CODE);
        assert_eq!(pj["apk_version_name"], DROP_APK_VERSION_NAME);
        assert_eq!(pj["apk_path"], expected_path);

        // Reject unauthenticated.
        assert_eq!(http_req(srv.port, "GET", "/download/lumo-drop.apk", &[], b"").0, 403);
        assert_eq!(http_req(srv.port, "GET", &expected_path, &[], b"").0, 403);

        // Stream versioned /download/drop-v...apk via ?t=<session_pin> with unique filename + no-store + ETag.
        let mut s = TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.write_all(
            format!("GET {expected_path}?t={} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n", srv.pin)
                .as_bytes(),
        )
        .unwrap();
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).unwrap();
        let sep = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&buf[..sep]);
        assert!(head.starts_with("HTTP/1.1 200 OK"));
        assert!(head.contains("Content-Type: application/vnd.android.package-archive"));
        assert!(head.contains(&format!("attachment; filename=\"{expected_fname}\"")));
        assert!(head.contains("Cache-Control: no-store, no-cache, must-revalidate"));
        assert!(head.contains(&format!("ETag: \"{expected_hash6}\"")));
        assert_eq!(&buf[sep + 4..], fake_apk.as_slice());

        // Close QR -> pin fails, paired X-Lumo-Token still streams via legacy /download/lumo-drop.apk too.
        srv.set_qr_open(false).unwrap();
        assert_eq!(http_req(srv.port, "GET", &format!("/download/lumo-drop.apk?t={}", srv.pin), &[], b"").0, 403);
        let mut s2 = TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
        s2.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s2.write_all(
            format!("GET /download/lumo-drop.apk HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Lumo-Token: {paired_tok}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .unwrap();
        let mut buf2 = Vec::new();
        s2.read_to_end(&mut buf2).unwrap();
        let sep2 = buf2.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head2 = String::from_utf8_lossy(&buf2[..sep2]);
        assert!(head2.contains(&format!("attachment; filename=\"{expected_fname}\"")));
        assert_eq!(&buf2[sep2 + 4..], fake_apk.as_slice());

        srv.stop();
        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn chunked_upload_streams_exact_bytes_and_emits_received() {
        let events: Arc<Mutex<Vec<DropEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let ev_sink = events.clone();
        let tok = "abcdef0123456789abcdef0123456789".to_string();
        let mut srv = DropServer::start_with_options(
            DropServerOptions {
                pc_id: "2233445566778899".into(),
                tcp_port: 0,
                udp_port: 0,
                paired_tokens: vec![tok.clone()],
                qr_open: false,
                require_lan_ip: false,
                apk_override: Some(None),
            },
            Arc::new(move |ev| ev_sink.lock().unwrap().push(ev)),
        )
        .expect("start server");

        let chunk1 = b"Hello, ";
        let chunk2 = b"chunked Lumo Drop!";
        let mut expected = Vec::new();
        expected.extend_from_slice(chunk1);
        expected.extend_from_slice(chunk2);

        let fname = format!("lumo_chunked_test_{}.bin", std::process::id());
        let mut s = TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        write!(
            s,
            "PUT /api/upload?name={fname} HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Lumo-Token: {tok}\r\nTransfer-Encoding: chunked\r\nX-Lumo-Batch: 1/2\r\nConnection: close\r\n\r\n{:x}\r\n",
            chunk1.len()
        )
        .unwrap();
        s.write_all(chunk1).unwrap();
        write!(s, "\r\n{:x}\r\n", chunk2.len()).unwrap();
        s.write_all(chunk2).unwrap();
        s.write_all(b"\r\n0\r\n\r\n").unwrap();
        s.flush().unwrap();

        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "resp={resp}");

        let received_path = {
            let evs = events.lock().unwrap();
            evs.iter().find_map(|e| match e {
                DropEvent::Received { path, size, .. } => {
                    assert_eq!(*size, expected.len() as u64);
                    Some(path.clone())
                }
                _ => None,
            })
        }
        .expect("DropEvent::Received emitted");

        let disk = fs::read(&received_path).unwrap();
        assert_eq!(disk, expected);
        let _ = fs::remove_file(&received_path);
        srv.stop();
    }

    #[test]
    fn aborted_upload_deletes_partial_file_and_emits_canceled() {
        let events: Arc<Mutex<Vec<DropEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let ev_sink = events.clone();
        let tok = "fedcba9876543210fedcba9876543210".to_string();
        let mut srv = DropServer::start_with_options(
            DropServerOptions {
                pc_id: "3344556677889900".into(),
                tcp_port: 0,
                udp_port: 0,
                paired_tokens: vec![tok.clone()],
                qr_open: false,
                require_lan_ip: false,
                apk_override: Some(None),
            },
            Arc::new(move |ev| ev_sink.lock().unwrap().push(ev)),
        )
        .expect("start server");

        let fname = format!("lumo_abort_test_{}.bin", std::process::id());
        let expected_path = drop_folder().join(&fname);
        let _ = fs::remove_file(&expected_path);

        {
            let mut s = TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
            write!(
                s,
                "PUT /api/upload?name={fname} HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Lumo-Token: {tok}\r\nContent-Length: 1000000\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            s.write_all(&vec![0xAAu8; 4096]).unwrap();
            s.flush().unwrap();
            // Drop socket abruptly mid-body!
        }

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut saw_canceled = false;
        let mut saw_received = false;
        while Instant::now() < deadline {
            {
                let evs = events.lock().unwrap();
                saw_canceled = evs.iter().any(|e| matches!(e, DropEvent::Canceled { name } if name == &fname));
                saw_received = evs.iter().any(|e| matches!(e, DropEvent::Received { .. }));
            }
            if saw_canceled {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }

        assert!(saw_canceled, "expected DropEvent::Canceled for {fname}");
        assert!(!saw_received, "aborted upload must not emit DropEvent::Received");
        assert!(!expected_path.exists(), "partial file must be deleted: {expected_path:?}");
        srv.stop();
    }

    #[test]
    fn revoked_lumo_token_returns_401_unpaired_across_transfer_endpoints() {
        let tok = "11112222333344445555666677778888".to_string();
        let mut srv = DropServer::start_with_options(
            DropServerOptions {
                pc_id: "4455667788990011".into(),
                tcp_port: 0,
                udp_port: 0,
                paired_tokens: vec![tok.clone()],
                qr_open: false,
                require_lan_ip: false,
                apk_override: Some(None),
            },
            Arc::new(|_| {}),
        )
        .expect("start server");

        assert_eq!(http_req(srv.port, "GET", "/api/ping", &[("X-Lumo-Token", tok.as_str())], b"").0, 200);

        // Unpair on PC -> all transfer routes with revoked X-Lumo-Token return 401 + "unpaired".
        srv.set_paired_tokens(Vec::new());
        for (method, path, body) in [
            ("GET", "/api/ping", &b""[..]),
            ("POST", "/api/text", &b"hello"[..]),
            ("PUT", "/api/upload?name=test.bin", &b"abc"[..]),
        ] {
            let (code, resp) = http_req(srv.port, method, path, &[("X-Lumo-Token", tok.as_str())], body);
            assert_eq!(code, 401, "{method} {path} should return 401");
            assert!(resp.contains("\"unpaired\""), "{method} {path} body={resp}");
        }

        // Without X-Lumo-Token header, still returns 403 Forbidden.
        assert_eq!(http_req(srv.port, "GET", "/api/ping", &[], b"").0, 403);
        assert_eq!(http_req(srv.port, "GET", "/api/ping?t=stale", &[], b"").0, 403);
        srv.stop();
    }

    #[test]
    fn chunked_upload_with_size_and_batch_bytes_emits_matched_progress() {
        let events: Arc<Mutex<Vec<DropEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let ev_sink = events.clone();
        let tok = "99998888777766665555444433332222".to_string();
        let mut srv = DropServer::start_with_options(
            DropServerOptions {
                pc_id: "5566778899aabbcc".into(),
                tcp_port: 0,
                udp_port: 0,
                paired_tokens: vec![tok.clone()],
                qr_open: false,
                require_lan_ip: false,
                apk_override: Some(None),
            },
            Arc::new(move |ev| ev_sink.lock().unwrap().push(ev)),
        )
        .expect("start server");

        let chunk1 = vec![0x41u8; 2000];
        let chunk2 = vec![0x42u8; 2000];
        let fname = format!("lumo_batch_sync_{}.bin", std::process::id());
        let mut s = TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        // Batch of 10,000 bytes total: 6,000 bytes already done before this 4,000-byte file #2/2.
        write!(
            s,
            "PUT /api/upload?name={fname} HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Lumo-Token: {tok}\r\nTransfer-Encoding: chunked\r\nX-Lumo-Size: 4000\r\nX-Lumo-Batch: 2/2\r\nX-Lumo-Batch-Bytes: 6000/10000\r\nConnection: close\r\n\r\n{:x}\r\n",
            chunk1.len()
        )
        .unwrap();
        s.write_all(&chunk1).unwrap();
        write!(s, "\r\n{:x}\r\n", chunk2.len()).unwrap();
        s.write_all(&chunk2).unwrap();
        s.write_all(b"\r\n0\r\n\r\n").unwrap();
        s.flush().unwrap();

        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "resp={resp}");

        let evs = events.lock().unwrap();
        let incoming: Vec<_> = evs
            .iter()
            .filter_map(|e| match e {
                DropEvent::Incoming { done, total, batch, .. } => Some((*done, *total, *batch)),
                _ => None,
            })
            .collect();
        assert!(incoming.len() >= 2, "expected multiple matched progress events: {incoming:?}");
        // Initial event starts at 6000/10000 (60%), and every in-flight event is capped <= 9900/10000 until flush.
        assert_eq!(incoming[0], (6000, 10000, Some((2, 2))));
        for &(d, t, b) in &incoming {
            assert_eq!(t, 10000);
            assert_eq!(b, Some((2, 2)));
            assert!((6000..=9900).contains(&d), "unexpected in-flight done={d}/{t}");
        }
        assert!(incoming.iter().any(|&(d, _, _)| d >= 8000), "expected mid-batch progress >= 8000: {incoming:?}");

        let received_path = evs
            .iter()
            .find_map(|e| match e {
                DropEvent::Received { path, size, .. } => {
                    assert_eq!(*size, 4000);
                    Some(path.clone())
                }
                _ => None,
            })
            .expect("DropEvent::Received emitted");
        let _ = fs::remove_file(&received_path);
        srv.stop();
    }
}