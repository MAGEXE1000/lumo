//! High-speed local Wi-Fi Phone Drop (Android ↔ PC) server.
//!
//! Zero external crates, zero cloud, zero background CPU/RAM when off:
//! - Listens on `0.0.0.0:48321` (fallback to OS ephemeral port) only while active.
//! - Generates a 6-hex-char session token `pin` embedded in the QR URL.
//! - Serves a sleek dark-glass mobile PWA (`manifest.json` included so Android Chrome
//!   offers "Add to Home screen" for 1-tap reuse!).
//! - Streams uploads & downloads in **64 KB chunks** directly to/from disk
//!   (`%USERPROFILE%\Downloads\Lumo Drop\`) with zero full-file RAM buffering.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const DEFAULT_PORT: u16 = 48321;
const CHUNK_SIZE: usize = 64 * 1024;
const MAX_TEXT_BYTES: usize = 256 * 1024;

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
    Incoming { name: String, done: u64, total: u64 },
    Received { path: PathBuf, name: String, size: u64 },
    TextReceived(String),
}

pub struct DropServer {
    pub url: String,
    pub pin: String,
    pub lan_ip: String,
    pub port: u16,
    running: Arc<AtomicBool>,
    shelf: Arc<Mutex<Vec<SharedFile>>>,
    thread: Option<JoinHandle<()>>,
}

impl DropServer {
    /// Start the local Wi-Fi Phone Drop server on a dedicated background thread.
    pub fn start(on_event: Arc<dyn Fn(DropEvent) + Send + Sync>) -> Result<DropServer, String> {
        let lan_ip = detect_lan_ipv4().ok_or_else(|| "No active Wi-Fi or local network detected".to_string())?;
        let listener = TcpListener::bind(("0.0.0.0", DEFAULT_PORT))
            .or_else(|_| TcpListener::bind(("0.0.0.0", 0)))
            .map_err(|e| format!("Could not start local server: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("Could not read local port: {e}"))?
            .port();
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("Socket setup failed: {e}"))?;

        let pin = make_pin();
        let url = format!("http://{lan_ip}:{port}/?t={pin}");
        let running = Arc::new(AtomicBool::new(true));
        let shelf: Arc<Mutex<Vec<SharedFile>>> = Arc::new(Mutex::new(Vec::new()));

        let r_flag = running.clone();
        let r_pin = pin.clone();
        let r_shelf = shelf.clone();
        let thread = thread::Builder::new()
            .name("lumo-drop".into())
            .spawn(move || {
                while r_flag.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let pin = r_pin.clone();
                            let shelf = r_shelf.clone();
                            let cb = on_event.clone();
                            let _ = thread::Builder::new().name("lumo-drop-conn".into()).spawn(move || {
                                let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
                                let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
                                let _ = stream.set_nodelay(true);
                                let _ = handle_conn(stream, &pin, &shelf, &cb);
                            });
                        }
                        Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(60));
                        }
                        Err(_) => {
                            if !r_flag.load(Ordering::Relaxed) {
                                break;
                            }
                            thread::sleep(Duration::from_millis(120));
                        }
                    }
                }
            })
            .map_err(|e| format!("Could not spawn drop thread: {e}"))?;

        Ok(DropServer {
            url,
            pin,
            lan_ip: lan_ip.to_string(),
            port,
            running,
            shelf,
            thread: Some(thread),
        })
    }

    /// Synchronize the current File Shelf entries so the phone can download them immediately.
    pub fn sync_shelf(&self, files: Vec<SharedFile>) {
        if let Ok(mut guard) = self.shelf.lock() {
            *guard = files;
        }
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for DropServer {
    fn drop(&mut self) {
        self.stop();
    }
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

fn make_pin() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    let mixed = nanos ^ (pid.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    format!("{:06x}", (mixed ^ (mixed >> 24)) & 0x00FF_FFFF)
}

/// Extract a query parameter value from a URL path like `/api/upload?t=abc&name=foo%20bar.png`.
pub fn query_param(raw_path: &str, key: &str) -> Option<String> {
    let (_, q) = raw_path.split_once('?')?;
    for pair in q.split('&') {
        let (k, v) = pair.split_once('=')?;
        if k == key {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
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
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        format!("drop-{ts}.bin")
    } else if trimmed.len() > 180 {
        trimmed.chars().take(180).collect()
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

fn token_ok(raw_path: &str, expected: &str) -> bool {
    query_param(raw_path, "t").is_some_and(|t| t == expected)
}

fn handle_conn(
    stream: TcpStream,
    pin: &str,
    shelf: &Arc<Mutex<Vec<SharedFile>>>,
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

    let mut content_length: u64 = 0;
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
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<u64>().unwrap_or(0);
            }
        }
    }

    let mut writer = stream;
    if !token_ok(raw_target, pin) {
        return send_response(&mut writer, "403 Forbidden", "text/plain; charset=utf-8", b"Invalid or expired session token");
    }

    match (method, route) {
        ("GET", "/") => {
            let html = mobile_html(pin);
            send_response(&mut writer, "200 OK", "text/html; charset=utf-8", html.as_bytes())
        }
        ("GET", "/manifest.json") => {
            let m = manifest_json(pin);
            send_response(&mut writer, "200 OK", "application/manifest+json; charset=utf-8", m.as_bytes())
        }
        ("PUT", "/api/upload") => {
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

            let mut file = File::create(&dest)?;
            let mut buf = vec![0u8; CHUNK_SIZE];
            let mut done: u64 = 0;
            let total = content_length;
            let mut last_pct: u64 = 0;
            let mut last_emit = Instant::now() - Duration::from_secs(1);

            on_event(DropEvent::Incoming { name: final_name.clone(), done: 0, total });

            let mut remaining = content_length;
            while remaining > 0 {
                let want = (remaining as usize).min(buf.len());
                let n = reader.read(&mut buf[..want])?;
                if n == 0 {
                    break;
                }
                file.write_all(&buf[..n])?;
                done += n as u64;
                remaining -= n as u64;
                let pct = (done * 100).checked_div(total).unwrap_or(0);
                if pct >= last_pct + 4 || last_emit.elapsed() >= Duration::from_millis(120) {
                    last_pct = pct;
                    last_emit = Instant::now();
                    on_event(DropEvent::Incoming { name: final_name.clone(), done, total });
                }
            }
            file.flush()?;
            drop(file);

            on_event(DropEvent::Received { path: dest, name: final_name, size: done });
            let ok = serde_json::json!({ "ok": true, "bytes": done }).to_string();
            send_response(&mut writer, "200 OK", "application/json", ok.as_bytes())
        }
        ("POST", "/api/text") => {
            let cap = (content_length as usize).min(MAX_TEXT_BYTES);
            let mut body = vec![0u8; cap];
            reader.read_exact(&mut body).or_else(|_| -> std::io::Result<()> {
                let mut rest = Vec::new();
                reader.take(MAX_TEXT_BYTES as u64).read_to_end(&mut rest)?;
                body = rest;
                Ok(())
            })?;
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
        ("GET", "/api/shelf") => {
            let list: Vec<_> = shelf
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
        ("GET", p) if p.starts_with("/api/shelf/") => {
            let id = p.trim_start_matches("/api/shelf/").parse::<u64>().ok();
            let found = id.and_then(|id| shelf.lock().ok()?.iter().find(|f| f.id == id).cloned());
            let Some(sf) = found else {
                return send_response(&mut writer, "404 Not Found", "text/plain", b"File not found");
            };
            let Ok(mut f) = File::open(&sf.path) else {
                return send_response(&mut writer, "404 Not Found", "text/plain", b"Could not open file");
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
        _ => send_response(&mut writer, "404 Not Found", "text/plain", b"Not found"),
    }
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
        "name": "Lumo Drop",
        "short_name": "Lumo Drop",
        "display": "standalone",
        "start_url": format!("/?t={pin}"),
        "background_color": "#0b0c10",
        "theme_color": "#0b0c10",
        "icons": [{
            "src": "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 96 96'><rect width='96' height='96' rx='24' fill='%230b0c10'/><circle cx='48' cy='48' r='28' fill='%2338bdf8' fill-opacity='.2' stroke='%2338bdf8' stroke-width='4'/><path d='M48 62V36M37 46l11-11 11 11' stroke='%23fff' stroke-width='5' stroke-linecap='round' stroke-linejoin='round' fill='none'/></svg>",
            "sizes": "96x96",
            "type": "image/svg+xml"
        }]
    })
    .to_string()
}

fn mobile_html(pin: &str) -> String {
    format!(
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
<meta name="theme-color" content="#0b0c10">
<link rel="manifest" href="/manifest.json?t={pin}">
<title>Lumo Drop</title>
<style>
:root{{--bg:#0b0c10;--card:#14161e;--line:rgba(255,255,255,.09);--text:#f4f6fb;--dim:#8f96a6;--acc:#38bdf8;--ok:#34d399}}
*{{box-sizing:border-box;-webkit-tap-highlight-color:transparent}}
body{{margin:0;padding:20px 16px 36px;background:var(--bg);color:var(--text);font-family:system-ui,-apple-system,sans-serif;max-width:480px;margin:0 auto}}
.hdr{{display:flex;align-items:center;gap:12px;margin-bottom:18px}}
.logo{{width:40px;height:40px;border-radius:13px;background:rgba(56,189,248,.16);display:grid;place-items:center;color:var(--acc);font-weight:800}}
h1{{font-size:20px;margin:0;font-weight:750}}
.sub{{font-size:12.5px;color:var(--dim);margin-top:2px}}
.card{{background:var(--card);border:1px solid var(--line);border-radius:20px;padding:16px;margin-bottom:12px}}
.drop{{display:flex;flex-direction:column;align-items:center;justify-content:center;gap:8px;padding:28px 16px;border:1.5px dashed rgba(56,189,248,.5);border-radius:16px;background:rgba(56,189,248,.07);cursor:pointer;text-align:center}}
.drop strong{{font-size:16px}}
.drop span{{font-size:12.5px;color:var(--dim)}}
input[type=file]{{display:none}}
.prog{{display:none;margin-top:14px}}
.bar{{height:9px;border-radius:99px;background:rgba(255,255,255,.09);overflow:hidden}}
.fill{{height:100%;width:0;border-radius:99px;background:var(--acc);transition:width .08s linear}}
.meta{{display:flex;justify-content:space-between;font-size:12px;color:var(--dim);margin-top:6px}}
.row{{display:flex;gap:8px}}
input[type=text]{{flex:1;background:rgba(255,255,255,.06);border:1px solid var(--line);border-radius:13px;padding:11px 13px;color:var(--text);font-size:14px;outline:none}}
button,.btn{{background:var(--acc);color:#041019;border:0;border-radius:13px;padding:11px 16px;font-weight:700;font-size:14px;cursor:pointer;text-decoration:none;display:inline-flex;align-items:center;justify-content:center}}
.btn2{{background:rgba(255,255,255,.09);color:var(--text);width:100%;margin-top:8px}}
.item{{display:flex;align-items:center;justify-content:space-between;gap:10px;padding:10px 0;border-bottom:1px solid var(--line)}}
.item:last-child{{border-bottom:0}}
.iname{{font-size:14px;font-weight:600;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}
.isize{{font-size:11.5px;color:var(--dim)}}
.toast{{position:fixed;left:16px;right:16px;bottom:18px;max-width:448px;margin:0 auto;padding:12px 16px;border-radius:14px;background:var(--ok);color:#052e1b;font-weight:700;font-size:14px;text-align:center;opacity:0;transform:translateY(14px);transition:.22s ease;pointer-events:none}}
.toast.on{{opacity:1;transform:translateY(0)}}
h2{{font-size:13px;text-transform:uppercase;letter-spacing:.05em;color:var(--dim);margin:0 0 10px}}
</style>
</head>
<body>
<div class="hdr"><div class="logo">↑</div><div><h1>Lumo Drop</h1><div class="sub">Direct Wi-Fi transfer · Zero cloud</div></div></div>
<div class="card">
  <label class="drop" for="pick">
    <strong>Send photos, videos or files</strong>
    <span>Tap to pick one or multiple items at full Wi-Fi speed</span>
  </label>
  <input id="pick" type="file" multiple>
  <div class="prog" id="prog">
    <div class="bar"><div class="fill" id="fill"></div></div>
    <div class="meta"><span id="pname">Sending…</span><span id="ppct">0%</span></div>
  </div>
</div>
<div class="card">
  <h2>Send text or link to PC</h2>
  <div class="row">
    <input id="txt" type="text" placeholder="Paste link or message…">
    <button id="sendTxt">Send</button>
  </div>
  <button class="btn2" id="getClip">Copy PC clipboard</button>
</div>
<div class="card">
  <h2>From this PC (File Shelf)</h2>
  <div id="shelf"><div class="isize">Loading…</div></div>
</div>
<div class="toast" id="toast"></div>
<script>
const T="{pin}";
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

    #[test]
    fn sanitizes_traversal_and_invalid_windows_names() {
        assert_eq!(sanitize_filename("../../evil/secret.png"), "secret.png");
        assert_eq!(sanitize_filename(r"C:\tmp\my:bad*file?.jpg"), "my_bad_file_.jpg");
        assert!(sanitize_filename("...").starts_with("drop-"));
    }

    #[test]
    fn parses_query_params_and_validates_tokens() {
        let p = "/api/upload?t=a9f3c2&name=my%20photo+1.jpg";
        assert_eq!(query_param(p, "t").as_deref(), Some("a9f3c2"));
        assert_eq!(query_param(p, "name").as_deref(), Some("my photo 1.jpg"));
        assert!(token_ok(p, "a9f3c2"));
        assert!(!token_ok(p, "wrong"));
        assert!(!token_ok("/api/upload", "a9f3c2"));
    }
}
