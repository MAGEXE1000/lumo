//! Processor, memory, disks, network traffic. Read only while something shows them.
use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::IO::DeviceIoControl;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Disk {
    pub letter: char,
    pub label: String,
    pub free: u64,
    pub total: u64,
    /// How much of the time the drive it is on was at work, 0–1.
    pub busy: f32,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Stats {
    /// 0–1.
    pub cpu: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub disks: Vec<Disk>,
    /// Bytes per second.
    pub down: f64,
    pub up: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub exe: String,
    pub cpu: f32,
    pub memory: u64,
}

/// Rich per-app memory row for the scrollable Memory panel (aggregates all processes of an app).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct MemoryApp {
    /// Clean human-readable display name (e.g. `"Antigravity"`, `"Brave Nightly"`, `"Hyperbox"`).
    pub name: String,
    /// Full executable path.
    pub exe: String,
    /// Best icon key (`aumid` for packaged UWP apps, else full `exe` path).
    pub icon_key: String,
    /// UWP `AppUserModelId` if packaged, empty otherwise.
    pub aumid: String,
    /// Total private working memory across all processes of this app, in bytes.
    pub memory: u64,
    /// Rounded MB count for display.
    pub memory_mb: u64,
    /// Whether Smooth is permitted to close this app safely.
    pub can_close: bool,
}

#[derive(Default)]
pub struct Sampler {
    cpu: (u64, u64),
    net: Option<(u64, u64, Instant)>,
    /// Idle time and clock of each drive, by its number.
    drives: HashMap<u32, (i64, i64)>,
    /// `(creation_time, kernel + user)` per PID for `top()`.
    per_process: HashMap<u32, (u64, u64)>,
    process_total: u64,
    top_at: Option<Instant>,
    /// Bounded cache `(exe_lower -> (name, aumid, icon_key))` cleared when the panel closes.
    meta_cache: HashMap<String, (String, String, String)>,
}

fn ft(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}
fn cpu_times() -> (u64, u64) {
    let (mut i, mut k, mut u) = Default::default();
    unsafe {
        let _ = GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u));
    }
    // Kernel time includes idle time.
    (ft(i), ft(k) + ft(u))
}

impl Sampler {
    pub fn sample(&mut self, disks: bool, disk_activity: bool) -> Stats {
        let (idle, total) = cpu_times();
        let (di, dt) = (idle.saturating_sub(self.cpu.0), total.saturating_sub(self.cpu.1));
        let first = self.cpu.1 == 0;
        self.cpu = (idle, total);
        let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        unsafe {
            let _ = GlobalMemoryStatusEx(&mut m);
        }
        let (rx, tx) = traffic();
        let now = Instant::now();
        let (mut down, mut up) = (0.0, 0.0);
        if let Some((r0, t0, at)) = self.net {
            let s = (now - at).as_secs_f64().max(0.001);
            (down, up) = (rx.saturating_sub(r0) as f64 / s, tx.saturating_sub(t0) as f64 / s);
        }
        self.net = Some((rx, tx, now));
        let mut list = if disks { self::disks() } else { vec![] };
        if disk_activity && !list.is_empty() {
            self.activity(&mut list);
        } else {
            self.drives.clear();
        }
        Stats { cpu: if first || dt == 0 { 0.0 } else { 1.0 - di as f32 / dt as f32 }, mem_used: m.ullTotalPhys - m.ullAvailPhys, mem_total: m.ullTotalPhys, disks: list, down, up }
    }

    /// Partitions of one drive share its activity, as in Task Manager.
    fn activity(&mut self, disks: &mut [Disk]) {
        let mut seen = std::collections::HashMap::new();
        for d in disks {
            let Some(n) = drive(d.letter) else { continue };
            let Some(now) = seen.get(&n).copied().or_else(|| drive_times(n)) else { continue };
            seen.insert(n, now);
            d.busy = self.drives.get(&n).map_or(0.0, |was| busy(*was, now));
        }
        self.drives = seen;
    }

    /// Drop cached per-process timings so reopening the widget starts fresh.
    pub fn clear_top(&mut self) {
        self.per_process.clear();
        self.process_total = 0;
        self.top_at = None;
        self.meta_cache.clear();
    }

    /// The hungriest programs, processes of one program added together (case-insensitive exe grouping).
    pub fn top(&mut self, n: usize, by_memory: bool) -> Vec<Process> {
        let now = Instant::now();
        // When the widget was closed (e.g. with no stats island on the bar), old deltas are stale.
        if self.top_at.is_some_and(|t| now.saturating_duration_since(t) > Duration::from_secs(5)) {
            self.clear_top();
        }
        let mut by_exe: HashMap<String, (String, f32, u64)> = HashMap::new();
        let mut seen = HashMap::with_capacity(self.per_process.len());
        let (_, total) = cpu_times();
        let dt = total.saturating_sub(self.process_total).max(1);
        let mut buf = [0u16; 1024];
        unsafe {
            let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return vec![] };
            let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(s, &mut e).is_ok();
            while more {
                let pid = e.th32ProcessID;
                if let Some(p) = (pid > 4).then(|| OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()).flatten() {
                    let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
                    let _ = GetProcessMemoryInfo(p, &mut c as *mut _ as _, size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32);
                    let (mut a, mut b, mut k, mut u) = Default::default();
                    let _ = GetProcessTimes(p, &mut a, &mut b, &mut k, &mut u);
                    let mut len = buf.len() as u32;
                    let exe = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).map(|_| String::from_utf16_lossy(&buf[..len as usize])).unwrap_or_default();
                    let _ = CloseHandle(p);
                    let (created, used) = (ft(a), ft(k) + ft(u));
                    let cpu = process_cpu(self.per_process.get(&pid).copied(), created, used, dt);
                    seen.insert(pid, (created, used));
                    if !exe.is_empty() {
                        let key = exe.to_ascii_lowercase();
                        let entry = by_exe.entry(key).or_insert_with(|| (exe, 0.0, 0));
                        entry.1 += cpu;
                        entry.2 += c.PrivateUsage as u64;
                    }
                }
                more = Process32NextW(s, &mut e).is_ok();
            }
            let _ = CloseHandle(s);
        }
        self.per_process = seen;
        self.process_total = total;
        self.top_at = Some(now);
        let mut out: Vec<Process> = by_exe.into_values().map(|(exe, cpu, memory)| Process { exe, cpu, memory }).collect();
        if by_memory {
            out.sort_by_key(|p| std::cmp::Reverse(p.memory));
        } else {
            out.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.memory.cmp(&a.memory)));
        }
        out.truncate(n);
        out
    }

    /// Return up to `limit` notable running user apps sorted by private RAM descending (default up
    /// to 40 for the scrollable Memory view), with clean display names, AUMIDs, and icon keys.
    pub fn top_memory(&mut self, limit: usize) -> Vec<MemoryApp> {
        let mut by_exe: HashMap<String, (String, String, u64)> = HashMap::new();
        let mut buf = [0u16; 1024];
        let mut abuf = [0u16; 256];
        let self_pid = unsafe { GetCurrentProcessId() };
        unsafe {
            let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return vec![] };
            let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(s, &mut e).is_ok();
            while more {
                let pid = e.th32ProcessID;
                if pid > 4 && pid != self_pid {
                    if let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                        let mut c = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
                        let ok = GetProcessMemoryInfo(p, &mut c as *mut _ as _, c.cb).is_ok();
                        let mut len = buf.len() as u32;
                        let exe = if ok && c.PrivateUsage > 0 {
                            QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
                                .map(|_| String::from_utf16_lossy(&buf[..len as usize]))
                                .unwrap_or_default()
                        } else {
                            String::new()
                        };
                        let key = exe.to_ascii_lowercase();
                        let need_aumid = !exe.is_empty()
                            && !is_system_memory_noise(&key)
                            && by_exe.get(&key).is_none_or(|v| v.1.is_empty())
                            && !self.meta_cache.contains_key(&key);
                        let aumid = if need_aumid {
                            let mut an = abuf.len() as u32;
                            if GetApplicationUserModelId(p, &mut an, Some(PWSTR(abuf.as_mut_ptr()))).is_ok() {
                                crate::util::text(&abuf)
                            } else {
                                String::new()
                            }
                        } else {
                            String::new()
                        };
                        let _ = CloseHandle(p);
                        if !exe.is_empty() && !is_system_memory_noise(&key) {
                            let entry = by_exe.entry(key).or_insert_with(|| (exe, String::new(), 0));
                            if entry.1.is_empty() && !aumid.is_empty() {
                                entry.1 = aumid;
                            }
                            entry.2 += c.PrivateUsage as u64;
                        }
                    }
                }
                more = Process32NextW(s, &mut e).is_ok();
            }
            let _ = CloseHandle(s);
        }

        if self.meta_cache.len() > 128 {
            self.meta_cache.clear();
        }

        let mut rows: Vec<(String, String, String, u64)> = by_exe
            .into_iter()
            .filter(|(_, (_, _, mem))| *mem >= 1024 * 1024)
            .map(|(k, (exe, aumid, mem))| (k, exe, aumid, mem))
            .collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.3));
        rows.truncate(limit);

        rows.into_iter()
            .filter_map(|(key, exe, raw_aumid, memory)| {
                let (name, aumid, icon_key) = self
                    .meta_cache
                    .entry(key.clone())
                    .or_insert_with(|| resolve_memory_meta(&exe, &raw_aumid))
                    .clone();
                if is_memory_app_noise(&name, &aumid) {
                    return None;
                }
                let memory_mb = (memory + 512 * 1024) / (1024 * 1024);
                let can_close = can_close_exe_path(&key);
                Some(MemoryApp { name, exe, icon_key, aumid, memory, memory_mb, can_close })
            })
            .collect()
    }
}

/// Standalone snapshot of notable running user apps sorted by memory descending (up to `limit`,
/// e.g. 40 for the scrollable Memory list).
pub fn memory_apps(limit: usize) -> Vec<MemoryApp> {
    let mut s = Sampler::default();
    s.top_memory(limit)
}

/// Open Windows Task Manager.
pub fn open_task_manager() -> bool {
    crate::util::open("taskmgr.exe")
}

fn can_close_exe_path(low: &str) -> bool {
    !low.is_empty() && !low.ends_with("\\lumo.exe") && !low.ends_with("\\smooth.exe") && !low.ends_with("\\explorer.exe") && !low.contains("\\windows\\system32\\")
}

fn is_system_memory_noise(low: &str) -> bool {
    if low.is_empty() || low.ends_with("\\lumo.exe") || low.ends_with("\\smooth.exe") || low.ends_with("\\explorer.exe") {
        return true;
    }
    if low.contains("\\windows\\systemapps\\")
        || low.contains("\\windows\\immersivecontrolpanel\\")
        || low.contains("\\windows defender\\")
        || low.contains("\\microsoft\\edgewebview\\")
    {
        return true;
    }
    let stem = crate::apps::exe_stem(low);
    // Filter out background COM servers, Store background extensions, console hosts, and OS daemons.
    if matches!(
        stem.as_str(),
        "svchost"
            | "dwm"
            | "csrss"
            | "smss"
            | "wininit"
            | "services"
            | "lsass"
            | "fontdrvhost"
            | "msmpeng"
            | "searchindexer"
            | "runtimebroker"
            | "sihost"
            | "ctfmon"
            | "conhost"
            | "openconsole"
            | "cmd"
            | "dllhost"
            | "wmiprvse"
            | "audiodg"
            | "spoolsv"
            | "taskhostw"
            | "backgroundtaskhost"
            | "applicationframehost"
            | "textinputhost"
            | "shellexperiencehost"
            | "startmenuexperiencehost"
            | "searchhost"
            | "crashpad_handler"
            | "webview2"
            | "windowspackagemanagerserver"
            | "wingetcomserver"
            | "winget"
            | "storedesktopextension"
            | "storeexperiencehost"
            | "winstore.app"
            | "securityhealthsystray"
            | "securityhealthservice"
            | "widgets"
            | "widgetservice"
            | "phoneexperiencehost"
            | "crossdeviceservice"
    ) {
        return true;
    }
    if low.contains("\\windows\\system32\\") || low.contains("\\windows\\syswow64\\") {
        // Keep genuine user-launched desktop utilities like Task Manager, Notepad, Paint, Regedit.
        return !matches!(stem.as_str(), "notepad" | "mspaint" | "taskmgr" | "regedit" | "mstsc" | "snippingtool");
    }
    false
}

fn is_memory_app_noise(name: &str, aumid: &str) -> bool {
    let n = name.trim().to_ascii_lowercase();
    let a = aumid.trim().to_ascii_lowercase();
    matches!(
        n.as_str(),
        "winget com server" | "microsoft store server" | "windows command processor" | "console window host" | "host process for windows services"
    ) || a.ends_with("!wingetcomserver")
        || a.ends_with("!storedesktopextension")
        || a.contains("desktopappinstaller")
}

fn resolve_memory_meta(exe: &str, aumid: &str) -> (String, String, String) {
    let name = if !aumid.is_empty() {
        let s = crate::apps::sender_name(aumid);
        if !s.is_empty() { s } else { crate::wins::describe(exe) }
    } else {
        crate::wins::describe(exe)
    };
    let clean_name = if name.trim().is_empty() { crate::util::file_stem(exe) } else { name };
    // Prefer `exe` when it sits inside `WindowsApps\<Package>\...` (direct AppxManifest lookup
    // works even when `GetApplicationUserModelId` returns a non-`!App` sub-id like Snipping Tool!),
    // else use `aumid` or `exe`.
    let icon_key = if !aumid.is_empty() && crate::apps::package_root(aumid).is_some() {
        aumid.to_string()
    } else if !exe.is_empty() && crate::apps::package_root(exe).is_some() {
        exe.to_string()
    } else if !aumid.is_empty() {
        aumid.to_string()
    } else {
        exe.to_string()
    };
    (clean_name, aumid.to_string(), icon_key)
}

fn process_cpu(old: Option<(u64, u64)>, created: u64, used: u64, dt: u64) -> f32 {
    match old {
        // Ignore a reused PID so a new process does not inherit an old one's CPU delta.
        Some((old_created, old_used)) if old_created == created && dt > 0 => used.saturating_sub(old_used) as f32 / dt as f32,
        _ => 0.0,
    }
}

fn traffic() -> (u64, u64) {
    unsafe {
        // Only the interface that leads to the internet; virtual ones would count twice.
        let mut i = 0u32;
        if GetBestInterface(u32::from_le_bytes([1, 1, 1, 1]), &mut i) != 0 {
            return (0, 0);
        }
        let mut row = MIB_IF_ROW2 { InterfaceIndex: i, ..Default::default() };
        if GetIfEntry2(&mut row).is_err() {
            return (0, 0);
        }
        (row.InOctets, row.OutOctets)
    }
}

/// The part of the time between two readings of (idle time, clock) that was not idle.
fn busy(was: (i64, i64), now: (i64, i64)) -> f32 {
    let (idle, time) = (now.0 - was.0, now.1 - was.1);
    if time <= 0 {
        return 0.0;
    }
    (1.0 - idle as f64 / time as f64).clamp(0.0, 1.0) as f32
}
/// Ask a drive something that needs no rights and does not wake it up.
fn ask<T: Default>(path: &str, code: u32) -> Option<T> {
    unsafe {
        let h = CreateFileW(&HSTRING::from(path), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, Default::default(), None).ok()?;
        let (mut out, mut n) = (T::default(), 0u32);
        let done = DeviceIoControl(h, code, None, 0, Some(&mut out as *mut T as _), size_of::<T>() as u32, Some(&mut n), None);
        let _ = CloseHandle(h);
        done.ok().map(|_| out)
    }
}
/// The number of the drive a letter is on. A volume over several drives has none.
fn drive(letter: char) -> Option<u32> {
    ask::<STORAGE_DEVICE_NUMBER>(&format!(r"\\.\{letter}:"), IOCTL_STORAGE_GET_DEVICE_NUMBER).map(|d| d.DeviceNumber)
}
fn drive_times(n: u32) -> Option<(i64, i64)> {
    ask::<DISK_PERFORMANCE>(&format!(r"\\.\PhysicalDrive{n}"), IOCTL_DISK_PERFORMANCE).map(|p| (p.IdleTime, p.QueryTime))
}

/// The letters of the disks that are built in, or behave like it.
pub(crate) fn fixed() -> Vec<char> {
    const FIXED: u32 = 3;
    let mask = unsafe { GetLogicalDrives() };
    let letters = (0..26u32).filter(|i| mask & (1 << i) != 0).map(|i| (b'A' + i as u8) as char);
    letters.filter(|l| unsafe { GetDriveTypeW(&HSTRING::from(format!("{l}:\\"))) == FIXED }).collect()
}
pub fn disks() -> Vec<Disk> {
    fixed()
        .into_iter()
        .filter_map(|letter| unsafe {
            let root = HSTRING::from(format!("{letter}:\\"));
            let (mut free, mut total) = (0u64, 0u64);
            GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut total), None).ok()?;
            let mut b = [0u16; 64];
            let _ = GetVolumeInformationW(&root, Some(&mut b), None, None, None, None);
            (total > 0).then(|| Disk { letter, label: crate::util::text(&b), free, total, busy: 0.0 })
        })
        .collect()
}

/// Close all instances of a program identified by `exe` path (for the Memory panel `Close` button).
/// Refuses to close Smooth itself, Windows Explorer/desktop shell, or core `System32` processes.
/// Posts `WM_CLOSE` to visible windows first; if headless, terminates matching user processes cleanly.
pub fn close_exe(exe: &str) -> bool {
    let low = exe.to_ascii_lowercase();
    if low.is_empty() || low.ends_with("\\lumo.exe") || low.ends_with("\\smooth.exe") || low.ends_with("\\explorer.exe") || low.contains("\\windows\\system32\\") {
        return false;
    }
    let lister = crate::wins::Lister::default();
    let mut closed = false;
    for w in lister.list().into_iter().filter(|w| w.exe.eq_ignore_ascii_case(exe)) {
        crate::wins::close(w.hwnd);
        closed = true;
    }
    if closed {
        return true;
    }
    let mut ended_any = false;
    let self_pid = unsafe { GetCurrentProcessId() };
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        let mut buf = [0u16; 1024];
        while more {
            let pid = e.th32ProcessID;
            if pid > 4 && pid != self_pid {
                if let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                    let mut n = buf.len() as u32;
                    let matched = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n)
                        .is_ok_and(|_| String::from_utf16_lossy(&buf[..n as usize]).eq_ignore_ascii_case(exe));
                    let _ = CloseHandle(p);
                    if matched {
                        ended_any |= crate::wins::end_task(pid);
                    }
                }
            }
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    ended_any
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn activity_is_the_time_not_idle() {
        assert_eq!(busy((0, 0), (75, 100)), 0.25);
        assert_eq!(busy((50, 100), (50, 200)), 1.0);
        // The two clocks are not read at the very same moment.
        assert_eq!(busy((0, 0), (101, 100)), 0.0);
        assert_eq!(busy((10, 100), (10, 100)), 0.0);
        // After a drive was taken out and another has its number.
        assert_eq!(busy((500, 900), (1, 2)), 0.0);
    }
    #[test]
    fn process_cpu_ignores_reused_pids_and_clears_state() {
        assert_eq!(process_cpu(None, 10, 50, 100), 0.0);
        assert_eq!(process_cpu(Some((10, 20)), 10, 45, 100), 0.25);
        assert_eq!(process_cpu(Some((10, 20)), 99, 45, 100), 0.0);
        let mut s = Sampler { process_total: 123, top_at: Some(Instant::now()), ..Default::default() };
        s.per_process.insert(42, (10, 20));
        s.clear_top();
        assert!(s.per_process.is_empty());
        assert_eq!(s.process_total, 0);
        assert!(s.top_at.is_none());
    }
    #[test]
    fn sample_skips_disks_and_clears_drive_history_when_unused() {
        let mut s = Sampler::default();
        s.drives.insert(0, (10, 20));
        let out = s.sample(false, false);
        assert!(out.disks.is_empty());
        assert!(s.drives.is_empty());
    }
    #[test]
    fn memory_noise_filter_hides_core_os_and_keeps_user_apps() {
        assert!(is_system_memory_noise(r"c:\windows\system32\svchost.exe"));
        assert!(is_system_memory_noise(r"c:\windows\system32\cmd.exe"));
        assert!(is_system_memory_noise(r"c:\windows\system32\conhost.exe"));
        assert!(is_system_memory_noise(r"c:\program files\windowsapps\microsoft.desktopappinstaller_1.0\windowspackagemanagerserver.exe"));
        assert!(is_system_memory_noise(r"c:\program files\windowsapps\microsoft.windowsstore_1.0\storedesktopextension.exe"));
        assert!(is_system_memory_noise(r"c:\windows\explorer.exe"));
        assert!(is_system_memory_noise(r"c:\users\me\appdata\local\smooth\smooth.exe"));
        assert!(is_system_memory_noise(r"c:\windows\systemapps\microsoft.windows.startmenuexperiencehost_cw5n1h2txyewy\startmenuexperiencehost.exe"));
        assert!(is_memory_app_noise("WinGet COM Server", "Microsoft.DesktopAppInstaller_8wekyb3d8bbwe!WinGetComServer"));
        assert!(is_memory_app_noise("Microsoft Store Server", "Microsoft.WindowsStore_8wekyb3d8bbwe!StoreDesktopExtension"));
        assert!(is_memory_app_noise("Windows Command Processor", ""));
        assert!(!is_system_memory_noise(r"c:\users\me\appdata\local\programs\antigravity\antigravity.exe"));
        assert!(!is_system_memory_noise(r"c:\program files\windowsapps\microsoft.xboxgamingoverlay_1.0\gamebarftserver.exe"));
        assert!(!is_system_memory_noise(r"c:\program files\windowsapps\microsoft.screensketch_1.0\snippingtool.exe"));
        assert!(!is_system_memory_noise(r"c:\windows\system32\notepad.exe"));
        assert!(can_close_exe_path(r"c:\users\me\appdata\local\hyperbox\current\hyperbox.exe"));
        assert!(!can_close_exe_path(r"c:\windows\explorer.exe"));
    }
}
