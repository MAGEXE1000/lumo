//! Lazy native Win32 Task Manager backend for Lumo.
//!
//! Zero overhead while closed: `TaskMgrSampler` is ONLY allocated while `What::Tasks` is open,
//! collects real processes, groups (Apps vs Background), TCP/UDP listening ports (`:port` search!),
//! system performance waveforms (60-second ring buffers), hardware names, and Windows Services,
//! and drops all caches immediately when the window closes.
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::mem::size_of;
use std::time::{Duration, Instant};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND, LPARAM};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, GetIfTable2, MIB_IF_TABLE2, MIB_TCPTABLE_OWNER_PID,
    MIB_UDPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};
const AF_INET_U32: u32 = 2;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY_LOCAL_MACHINE, KEY_READ};
use windows::Win32::System::Services::{
    CloseServiceHandle, ControlService, EnumServicesStatusExW, OpenSCManagerW, OpenServiceW,
    StartServiceW, ENUM_SERVICE_STATUS_PROCESSW, SC_ENUM_PROCESS_INFO, SC_MANAGER_ENUMERATE_SERVICE,
    SERVICE_CONTROL_STOP, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_STATE_ALL,
    SERVICE_STOP, SERVICE_WIN32,
};
use windows::Win32::System::SystemInformation::{GetSystemInfo, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO};
use windows::Win32::System::Threading::{
    GetPriorityClass, GetSystemTimes, OpenProcess, QueryFullProcessImageNameW, SetPriorityClass,
    SetProcessInformation, TerminateProcess, ProcessPowerThrottling, ABOVE_NORMAL_PRIORITY_CLASS,
    BELOW_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
    PROCESS_NAME_WIN32, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_TERMINATE,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, SW_SHOWNORMAL,
};

const HIST_LEN: usize = 60;
const SYSTEM_PROCESS_INFORMATION_CLASS: u32 = 5;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
const INITIAL_NT_BUF_LEN: usize = 256 * 1024;
const MAX_NT_BUF_LEN: usize = 16 * 1024 * 1024;

#[link(name = "ntdll")]
extern "system" {
    fn NtQuerySystemInformation(
        system_information_class: u32,
        system_information: *mut c_void,
        system_information_length: u32,
        return_length: *mut u32,
    ) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *const u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SystemProcessInformation {
    next_entry_offset: u32,
    number_of_threads: u32,
    working_set_private_size: i64,
    hard_fault_count: u32,
    number_of_threads_high_watermark: u32,
    cycle_time: u64,
    create_time: i64,
    user_time: i64,
    kernel_time: i64,
    image_name: UnicodeString,
    base_priority: i32,
    unique_process_id: usize,
    inherited_from_unique_process_id: usize,
    handle_count: u32,
    session_id: u32,
    unique_process_key: usize,
    peak_virtual_size: usize,
    virtual_size: usize,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_page_count: usize,
    read_operation_count: i64,
    write_operation_count: i64,
    other_operation_count: i64,
    read_transfer_count: i64,
    write_transfer_count: i64,
    other_transfer_count: i64,
}

struct NtProc {
    pid: u32,
    name: String,
    created: u64,
    cpu_time: u64,
    mem_bytes: u64,
    io_bytes: u64,
}

/// Pure, testable reconciliation of `NtQuerySystemInformation` process CPU deltas with
/// `GetSystemTimes` `(idle_delta, total_delta)`.
///
/// Returns `(header_cpu_pct, per_pid_pcts, interrupts_pct)` such that
/// `sum(per_pid_pcts) + interrupts_pct ≈ header_cpu_pct`.
pub fn compute_cpu_percentages(
    idle_delta: u64,
    proc_deltas: &[(u32, u64)],
    sys_times_delta: Option<(u64, u64)>,
) -> (f32, Vec<(u32, f32)>, f32) {
    let active_procs = proc_deltas
        .iter()
        .fold(0u64, |acc, &(_, d)| acc.saturating_add(d));
    let total_nt = idle_delta.saturating_add(active_procs);
    let (di, dt) = sys_times_delta.unwrap_or((0, 0));
    if total_nt == 0 && dt == 0 {
        let zeros = proc_deltas.iter().map(|&(pid, _)| (pid, 0.0)).collect();
        return (0.0, zeros, 0.0);
    }
    let denom = dt.max(total_nt).max(1);
    let sys_active = if dt > 0 {
        dt.saturating_sub(di).max(active_procs)
    } else {
        active_procs
    };
    let denom_f = denom as f64;
    let header_cpu_pct = ((sys_active as f64 / denom_f) * 100.0).clamp(0.0, 100.0) as f32;
    let per_pid = proc_deltas
        .iter()
        .map(|&(pid, d)| (pid, ((d as f64 / denom_f) * 100.0).clamp(0.0, 100.0) as f32))
        .collect();
    let interrupts_ticks = sys_active.saturating_sub(active_procs);
    let interrupts_pct = ((interrupts_ticks as f64 / denom_f) * 100.0).clamp(0.0, 100.0) as f32;
    (header_cpu_pct, per_pid, interrupts_pct)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ProcPriority {
    Low,
    BelowNormal,
    #[default]
    Normal,
    AboveNormal,
    High,
}

impl ProcPriority {
    pub fn from_class(c: u32) -> Self {
        if c == IDLE_PRIORITY_CLASS.0 {
            Self::Low
        } else if c == BELOW_NORMAL_PRIORITY_CLASS.0 {
            Self::BelowNormal
        } else if c == ABOVE_NORMAL_PRIORITY_CLASS.0 {
            Self::AboveNormal
        } else if c == HIGH_PRIORITY_CLASS.0 {
            Self::High
        } else {
            Self::Normal
        }
    }

    pub fn to_class(self) -> u32 {
        match self {
            Self::Low => IDLE_PRIORITY_CLASS.0,
            Self::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS.0,
            Self::Normal => NORMAL_PRIORITY_CLASS.0,
            Self::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS.0,
            Self::High => HIGH_PRIORITY_CLASS.0,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Low => Self::BelowNormal,
            Self::BelowNormal => Self::Normal,
            Self::Normal => Self::AboveNormal,
            Self::AboveNormal => Self::High,
            Self::High => Self::Low,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::BelowNormal => "Below normal",
            Self::Normal => "Normal",
            Self::AboveNormal => "Above normal",
            Self::High => "High",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProcessRow {
    pub pid: u32,
    pub name: String,
    pub exe: String,
    pub icon_key: String,
    pub cpu_pct: f32,
    pub mem_bytes: u64,
    pub disk_bps: u64,
    pub gpu_pct: f32,
    pub is_app: bool,
    pub priority: ProcPriority,
    pub efficiency: bool,
    pub ports: Vec<u16>,
    pub status: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProcessGroup {
    pub key: String,
    pub name: String,
    pub exe: String,
    pub icon_key: String,
    pub is_app: bool,
    pub cpu_pct: f32,
    pub mem_bytes: u64,
    pub disk_bps: u64,
    pub gpu_pct: f32,
    pub pids: Vec<u32>,
    pub children: Vec<ProcessRow>,
}

impl ProcessGroup {
    /// Returns true if this group matches a search query (supporting `:port` syntax like `:3000`!).
    pub fn matches(&self, query: &str) -> bool {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return true;
        }
        if let Some(port_s) = q.strip_prefix(':') {
            if let Ok(port) = port_s.parse::<u16>() {
                return self.children.iter().any(|c| c.ports.contains(&port));
            }
            if port_s.is_empty() {
                return self.children.iter().any(|c| !c.ports.is_empty());
            }
            return self.children.iter().any(|c| c.ports.iter().any(|p| p.to_string().contains(port_s)));
        }
        if self.name.to_ascii_lowercase().contains(&q) || self.exe.to_ascii_lowercase().contains(&q) {
            return true;
        }
        self.children.iter().any(|c| {
            c.pid.to_string().contains(&q)
                || c.name.to_ascii_lowercase().contains(&q)
                || c.exe.to_ascii_lowercase().contains(&q)
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceRow {
    pub name: String,
    pub display: String,
    pub pid: u32,
    pub running: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PerfSnapshot {
    pub cpu_pct: f32,
    pub cpu_name: String,
    pub cores: u32,
    pub logical: u32,
    pub mem_pct: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub disk_pct: f32,
    pub disk_bps: u64,
    pub net_pct: f32,
    pub net_bps: u64,
    pub gpu_pct: f32,
    pub gpu_name: String,
    pub processes: u32,
    pub threads: u32,
    pub handles: u32,
    pub uptime_secs: u64,
    pub cpu_hist: Vec<f32>,
    pub mem_hist: Vec<f32>,
    pub disk_hist: Vec<f32>,
    pub net_hist: Vec<f32>,
    pub gpu_hist: Vec<f32>,
    /// `(name, icon_key, cpu_pct)` for the top 4 consumers strip.
    pub top_consumers: Vec<(String, String, f32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TaskMgrSnapshot {
    pub groups: Vec<ProcessGroup>,
    pub apps_count: usize,
    pub background_count: usize,
    pub perf: PerfSnapshot,
    pub services: Vec<ServiceRow>,
}

#[derive(Default)]
pub struct TaskMgrSampler {
    has_baseline: bool,
    sys_cpu: (u64, u64),
    prev_idle_nt: u64,
    nt_buf: Vec<u8>,
    prev_proc: HashMap<u32, (u64, u64, u64, Instant)>,
    /// Per-PID immutable metadata cache (`(created_ft, exe, aumid, priority)`).
    /// Failures are also cached so steady-state ticks perform zero `OpenProcess` calls.
    pid_meta: HashMap<u32, (u64, String, String, ProcPriority)>,
    prev_net: Option<(u64, Instant)>,
    last_services: Option<(Instant, Vec<ServiceRow>)>,
    meta_cache: HashMap<String, (String, String)>,
    cpu_name: String,
    gpu_name: String,
    cores: u32,
    logical: u32,
    cpu_hist: VecDeque<f32>,
    mem_hist: VecDeque<f32>,
    disk_hist: VecDeque<f32>,
    net_hist: VecDeque<f32>,
    gpu_hist: VecDeque<f32>,
    efficiency_pids: HashSet<u32>,
}

impl TaskMgrSampler {
    pub fn new() -> Self {
        let logical = unsafe {
            let mut si = SYSTEM_INFO::default();
            GetSystemInfo(&mut si);
            si.dwNumberOfProcessors.max(1)
        };
        let cores = (logical / 2).max(1);
        Self {
            nt_buf: vec![0u8; INITIAL_NT_BUF_LEN],
            cpu_name: read_cpu_name(),
            gpu_name: read_gpu_name(),
            cores,
            logical,
            cpu_hist: VecDeque::from(vec![0.0; HIST_LEN]),
            mem_hist: VecDeque::from(vec![0.0; HIST_LEN]),
            disk_hist: VecDeque::from(vec![0.0; HIST_LEN]),
            net_hist: VecDeque::from(vec![0.0; HIST_LEN]),
            gpu_hist: VecDeque::from(vec![0.0; HIST_LEN]),
            ..Self::default()
        }
    }

    pub fn mark_efficiency(&mut self, pid: u32, on: bool) {
        if on {
            self.efficiency_pids.insert(pid);
        } else {
            self.efficiency_pids.remove(&pid);
        }
    }

    /// Collect one fresh Task Manager snapshot (intended to run strictly on-demand while `What::Tasks` is open).
    pub fn sample(&mut self, include_services: bool, need_ports: bool, include_net: bool) -> TaskMgrSnapshot {
        let now = Instant::now();
        let (idle, total) = cpu_times();
        let sys_delta = if self.has_baseline {
            Some((idle.saturating_sub(self.sys_cpu.0), total.saturating_sub(self.sys_cpu.1)))
        } else {
            None
        };
        self.sys_cpu = (idle, total);

        let mut mem_stat = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        unsafe { let _ = GlobalMemoryStatusEx(&mut mem_stat); }
        let mem_total = mem_stat.ullTotalPhys.max(1);
        let mem_used = mem_total.saturating_sub(mem_stat.ullAvailPhys);
        let mem_pct = (mem_used as f32 / mem_total as f32 * 100.0).clamp(0.0, 100.0);

        let mut pi = PERFORMANCE_INFORMATION { cb: size_of::<PERFORMANCE_INFORMATION>() as u32, ..Default::default() };
        unsafe { let _ = GetPerformanceInfo(&mut pi, pi.cb); }

        let (net_bps, net_pct) = if include_net {
            let net_bytes = total_net_bytes();
            let bps = if let Some((prev, at)) = self.prev_net {
                let secs = (now - at).as_secs_f64().max(0.05);
                (net_bytes.saturating_sub(prev) as f64 / secs) as u64
            } else {
                0
            };
            self.prev_net = Some((net_bytes, now));
            // Scale relative to 1 Gbps baseline for waveform clarity (capped 0..100%).
            let pct = ((bps as f64 / 12_500_000.0) * 100.0).clamp(0.0, 100.0) as f32;
            (bps, pct)
        } else {
            self.prev_net = None;
            (0, 0.0)
        };

        let visible_pids = visible_window_pids();
        let ports_map = if need_ports { local_ports_by_pid() } else { HashMap::new() };

        let nt_snapshot = query_nt_processes(&mut self.nt_buf);
        let (idle_nt, nt_procs) = nt_snapshot.unwrap_or((0, Vec::new()));

        let mut next_prev: HashMap<u32, (u64, u64, u64, Instant)> = HashMap::with_capacity(nt_procs.len());
        let mut proc_deltas: Vec<(u32, u64)> = Vec::with_capacity(nt_procs.len());
        let mut disk_by_pid: HashMap<u32, u64> = HashMap::with_capacity(nt_procs.len());
        let mut total_disk_bps = 0u64;

        for p in &nt_procs {
            let (cpu_d, disk_bps) = if self.has_baseline {
                if let Some(&(p_cr, p_used, p_io, p_at)) = self.prev_proc.get(&p.pid) {
                    if p_cr == p.created {
                        let secs = (now - p_at).as_secs_f64().max(0.05);
                        (
                            p.cpu_time.saturating_sub(p_used),
                            (p.io_bytes.saturating_sub(p_io) as f64 / secs) as u64,
                        )
                    } else {
                        (0, 0)
                    }
                } else {
                    (0, 0)
                }
            } else {
                (0, 0)
            };
            proc_deltas.push((p.pid, cpu_d));
            disk_by_pid.insert(p.pid, disk_bps);
            total_disk_bps = total_disk_bps.saturating_add(disk_bps);
            next_prev.insert(p.pid, (p.created, p.cpu_time, p.io_bytes, now));
        }

        let (sys_cpu_pct, per_pid_pcts, interrupts_pct) = if self.has_baseline && !nt_procs.is_empty() {
            let idle_delta = idle_nt.saturating_sub(self.prev_idle_nt);
            compute_cpu_percentages(idle_delta, &proc_deltas, sys_delta)
        } else {
            (0.0, Vec::new(), 0.0)
        };
        let cpu_by_pid: HashMap<u32, f32> = per_pid_pcts.into_iter().collect();

        if !nt_procs.is_empty() {
            self.prev_idle_nt = idle_nt;
            self.has_baseline = true;
        }

        let mut by_group: HashMap<String, ProcessGroup> = HashMap::new();
        let mut proc_buf = [0u16; 1024];
        let mut aumid_buf = [0u16; 256];

        for p in nt_procs {
            let pid = p.pid;
            let (exe, aumid, priority) = if pid > 4 {
                if let Some((c_ft, c_exe, c_aumid, c_pri)) = self.pid_meta.get(&pid) {
                    if *c_ft == p.created {
                        (c_exe.clone(), c_aumid.clone(), *c_pri)
                    } else {
                        let meta = query_pid_meta(pid, &mut proc_buf, &mut aumid_buf);
                        self.pid_meta.insert(pid, (p.created, meta.0.clone(), meta.1.clone(), meta.2));
                        meta
                    }
                } else {
                    let meta = query_pid_meta(pid, &mut proc_buf, &mut aumid_buf);
                    self.pid_meta.insert(pid, (p.created, meta.0.clone(), meta.1.clone(), meta.2));
                    meta
                }
            } else {
                (String::new(), String::new(), ProcPriority::Normal)
            };

            let cpu_pct = cpu_by_pid.get(&pid).copied().unwrap_or(0.0);
            let disk_bps = disk_by_pid.get(&pid).copied().unwrap_or(0);
            let raw_name = p.name;
            let key = if !exe.is_empty() {
                exe.to_ascii_lowercase()
            } else {
                raw_name.to_ascii_lowercase()
            };
            let (display_name, icon_key) = self
                .meta_cache
                .entry(key.clone())
                .or_insert_with(|| {
                    let nice = friendly_proc_name(&raw_name, &exe);
                    let ik = if !aumid.is_empty() { aumid.clone() } else { exe.clone() };
                    (nice, ik)
                })
                .clone();
            let is_app = pid > 4 && visible_pids.contains(&pid);
            let eff = pid > 4 && self.efficiency_pids.contains(&pid);
            let status = if pid == 4 {
                "Kernel"
            } else if eff {
                "Efficiency"
            } else {
                "Running"
            };
            let row = ProcessRow {
                pid,
                name: raw_name,
                exe: exe.clone(),
                icon_key: icon_key.clone(),
                cpu_pct,
                mem_bytes: p.mem_bytes,
                disk_bps,
                gpu_pct: 0.0,
                is_app,
                priority,
                efficiency: eff,
                ports: ports_map.get(&pid).cloned().unwrap_or_default(),
                status,
            };
            let grp = by_group.entry(key.clone()).or_insert_with(|| ProcessGroup {
                key,
                name: display_name,
                exe,
                icon_key,
                is_app,
                cpu_pct: 0.0,
                mem_bytes: 0,
                disk_bps: 0,
                gpu_pct: 0.0,
                pids: Vec::new(),
                children: Vec::new(),
            });
            grp.is_app |= is_app;
            grp.cpu_pct += cpu_pct;
            grp.mem_bytes = grp.mem_bytes.saturating_add(p.mem_bytes);
            grp.disk_bps = grp.disk_bps.saturating_add(disk_bps);
            grp.pids.push(pid);
            grp.children.push(row);
        }

        self.pid_meta.retain(|pid, _| next_prev.contains_key(pid));
        self.prev_proc = next_prev;

        let mut groups: Vec<ProcessGroup> = by_group.into_values().collect();
        if interrupts_pct >= 0.5 {
            let row = ProcessRow {
                pid: 0,
                name: "System Interrupts".into(),
                exe: String::new(),
                icon_key: String::new(),
                cpu_pct: interrupts_pct,
                mem_bytes: 0,
                disk_bps: 0,
                gpu_pct: 0.0,
                is_app: false,
                priority: ProcPriority::Normal,
                efficiency: false,
                ports: Vec::new(),
                status: "Kernel",
            };
            groups.push(ProcessGroup {
                key: "__system_interrupts__".into(),
                name: "System Interrupts".into(),
                exe: String::new(),
                icon_key: String::new(),
                is_app: false,
                cpu_pct: interrupts_pct,
                mem_bytes: 0,
                disk_bps: 0,
                gpu_pct: 0.0,
                pids: vec![0],
                children: vec![row],
            });
        }
        for g in &mut groups {
            g.children.sort_by_key(|c| std::cmp::Reverse(c.mem_bytes));
            g.cpu_pct = g.cpu_pct.min(100.0);
        }
        groups.sort_by_key(|a| std::cmp::Reverse(a.mem_bytes));
        let apps_count = groups.iter().filter(|g| g.is_app).count();
        let background_count = groups.len().saturating_sub(apps_count);

        // Scale disk throughput against 50 MB/s active ceiling for crisp sparkline motion.
        let disk_pct = ((total_disk_bps as f64 / 50_000_000.0) * 100.0).clamp(0.0, 100.0) as f32;
        let gpu_pct = 0.0f32;

        push_hist(&mut self.cpu_hist, sys_cpu_pct / 100.0);
        push_hist(&mut self.mem_hist, mem_pct / 100.0);
        push_hist(&mut self.disk_hist, disk_pct / 100.0);
        push_hist(&mut self.net_hist, net_pct / 100.0);
        push_hist(&mut self.gpu_hist, gpu_pct / 100.0);

        let mut top_by_cpu: Vec<&ProcessGroup> = groups.iter().collect();
        top_by_cpu.sort_by(|a, b| b.cpu_pct.total_cmp(&a.cpu_pct).then(b.mem_bytes.cmp(&a.mem_bytes)));
        let top_consumers = top_by_cpu
            .into_iter()
            .take(4)
            .map(|g| (g.name.clone(), g.icon_key.clone(), g.cpu_pct))
            .collect();

        let services = if include_services {
            let need = self.last_services.as_ref().is_none_or(|(t, _)| now.saturating_duration_since(*t) >= Duration::from_secs(5));
            if need {
                let s = enumerate_services();
                self.last_services = Some((now, s.clone()));
                s
            } else {
                self.last_services.as_ref().map(|(_, s)| s.clone()).unwrap_or_default()
            }
        } else {
            Vec::new()
        };

        let uptime_secs = unsafe { GetTickCount64() / 1000 };
        TaskMgrSnapshot {
            groups,
            apps_count,
            background_count,
            perf: PerfSnapshot {
                cpu_pct: sys_cpu_pct,
                cpu_name: self.cpu_name.clone(),
                cores: self.cores,
                logical: self.logical,
                mem_pct,
                mem_used,
                mem_total,
                disk_pct,
                disk_bps: total_disk_bps,
                net_pct,
                net_bps,
                gpu_pct,
                gpu_name: self.gpu_name.clone(),
                processes: pi.ProcessCount,
                threads: pi.ThreadCount,
                handles: pi.HandleCount,
                uptime_secs,
                cpu_hist: self.cpu_hist.iter().copied().collect(),
                mem_hist: self.mem_hist.iter().copied().collect(),
                disk_hist: self.disk_hist.iter().copied().collect(),
                net_hist: self.net_hist.iter().copied().collect(),
                gpu_hist: self.gpu_hist.iter().copied().collect(),
                top_consumers,
            },
            services,
        }
    }
}

fn push_hist(q: &mut VecDeque<f32>, v: f32) {
    if q.len() >= HIST_LEN {
        q.pop_front();
    }
    q.push_back(v.clamp(0.0, 1.0));
}

fn ft(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}

fn cpu_times() -> (u64, u64) {
    let (mut i, mut k, mut u) = Default::default();
    unsafe { let _ = GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)); }
    (ft(i), ft(k) + ft(u))
}

fn utf16_z(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn read_unicode_string(us: UnicodeString, buf: &[u8]) -> String {
    let byte_len = (us.length as usize) & !1;
    if us.buffer.is_null() || byte_len == 0 {
        return String::new();
    }
    let start = buf.as_ptr() as usize;
    let end = start + buf.len();
    let ptr = us.buffer as usize;
    if ptr < start || ptr.saturating_add(byte_len) > end {
        return String::new();
    }
    let rel = ptr - start;
    let bytes = &buf[rel..rel + byte_len];
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    let end_z = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end_z])
}

/// Query every running process (including `PID 4` System and all protected/PPL processes)
/// in ONE single `NtQuerySystemInformation(SystemProcessInformation)` call.
fn query_nt_processes(nt_buf: &mut Vec<u8>) -> Option<(u64, Vec<NtProc>)> {
    if nt_buf.len() < INITIAL_NT_BUF_LEN {
        nt_buf.resize(INITIAL_NT_BUF_LEN, 0);
    }
    let mut ret_len = 0u32;
    let mut ok = false;
    for _ in 0..6 {
        ret_len = 0;
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_PROCESS_INFORMATION_CLASS,
                nt_buf.as_mut_ptr() as *mut c_void,
                nt_buf.len() as u32,
                &mut ret_len,
            )
        };
        if status >= 0 {
            ok = true;
            break;
        }
        if status == STATUS_INFO_LENGTH_MISMATCH {
            let needed = ((ret_len as usize)
                .max(nt_buf.len().saturating_mul(2))
                .saturating_add(64 * 1024))
            .min(MAX_NT_BUF_LEN);
            if needed <= nt_buf.len() {
                return None;
            }
            nt_buf.resize(needed, 0);
        } else {
            return None;
        }
    }
    if !ok {
        return None;
    }

    let limit = if ret_len > 0 && (ret_len as usize) <= nt_buf.len() {
        ret_len as usize
    } else {
        nt_buf.len()
    };
    let mut idle_nt = 0u64;
    let mut procs = Vec::with_capacity(256);
    let mut offset = 0usize;
    let entry_size = size_of::<SystemProcessInformation>();

    while offset.saturating_add(entry_size) <= limit {
        let info = unsafe {
            std::ptr::read_unaligned(nt_buf.as_ptr().add(offset) as *const SystemProcessInformation)
        };
        let pid = info.unique_process_id as u32;
        let cpu_time = (info.kernel_time.max(0) as u64).saturating_add(info.user_time.max(0) as u64);
        if pid == 0 {
            idle_nt = idle_nt.saturating_add(cpu_time);
        } else {
            let raw = read_unicode_string(info.image_name, nt_buf);
            let name = if raw.is_empty() && pid == 4 {
                "System".into()
            } else {
                raw
            };
            let mem_bytes = if info.working_set_private_size > 0 {
                info.working_set_private_size as u64
            } else if info.private_page_count > 0 {
                info.private_page_count as u64
            } else {
                info.working_set_size as u64
            };
            let io_bytes = (info.read_transfer_count.max(0) as u64)
                .saturating_add(info.write_transfer_count.max(0) as u64);
            let created = info.create_time.max(0) as u64;
            procs.push(NtProc { pid, name, created, cpu_time, mem_bytes, io_bytes });
        }
        if info.next_entry_offset == 0 {
            break;
        }
        let Some(next) = offset.checked_add(info.next_entry_offset as usize) else {
            break;
        };
        if next <= offset {
            break;
        }
        offset = next;
    }

    Some((idle_nt, procs))
}

fn query_pid_meta(pid: u32, proc_buf: &mut [u16; 1024], aumid_buf: &mut [u16; 256]) -> (String, String, ProcPriority) {
    let (mut exe, mut aumid, mut priority) = (String::new(), String::new(), ProcPriority::Normal);
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut len = proc_buf.len() as u32;
            if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(proc_buf.as_mut_ptr()), &mut len).is_ok() {
                exe = String::from_utf16_lossy(&proc_buf[..len as usize]);
            }
            let pc = GetPriorityClass(h);
            if pc != 0 {
                priority = ProcPriority::from_class(pc);
            }
            let mut al = aumid_buf.len() as u32;
            if (exe.contains("\\WindowsApps\\") || exe.contains("\\SystemApps\\"))
                && GetApplicationUserModelId(h, &mut al, Some(PWSTR(aumid_buf.as_mut_ptr()))).is_ok()
            {
                aumid = String::from_utf16_lossy(&aumid_buf[..(al as usize).saturating_sub(1)]);
            }
            let _ = CloseHandle(h);
        }
    }
    (exe, aumid, priority)
}

fn friendly_proc_name(raw_exe: &str, path: &str) -> String {
    let stem = std::path::Path::new(if !path.is_empty() { path } else { raw_exe })
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| raw_exe.to_string());
    let low = stem.to_ascii_lowercase();
    if low.starts_with("lumo") {
        return "Lumo".into();
    }
    match low.as_str() {
        "system" => "System".into(),
        "msmpeng" => "Windows Defender".into(),
        "memcompression" | "memory compression" => "Memory Compression".into(),
        "chrome" => "Google Chrome".into(),
        "msedge" => "Microsoft Edge".into(),
        "brave" => "Brave".into(),
        "firefox" => "Firefox".into(),
        "explorer" => "File Explorer".into(),
        "code" => "VS Code".into(),
        "discord" => "Discord".into(),
        "spotify" => "Spotify".into(),
        "steam" | "steamwebhelper" => "Steam".into(),
        "windowsterminal" => "Terminal".into(),
        "svchost" => "Service Host".into(),
        "dwm" => "Desktop Window Manager".into(),
        _ => {
            let mut ch = stem.chars();
            match ch.next() {
                Some(first) => first.to_uppercase().collect::<String>() + ch.as_str(),
                None => stem,
            }
        }
    }
}

fn visible_window_pids() -> HashSet<u32> {
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        unsafe {
            if IsWindowVisible(hwnd).as_bool() && GetWindowTextLengthW(hwnd) > 0 {
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if pid > 4 {
                    let set = &mut *(lparam.0 as *mut HashSet<u32>);
                    set.insert(pid);
                }
            }
            true.into()
        }
    }
    let mut set = HashSet::new();
    unsafe { let _ = EnumWindows(Some(cb), LPARAM(&mut set as *mut _ as isize)); }
    set
}

fn local_ports_by_pid() -> HashMap<u32, Vec<u16>> {
    let mut out: HashMap<u32, Vec<u16>> = HashMap::new();
    unsafe {
        // TCP IPv4
        let mut sz = 0u32;
        let _ = GetExtendedTcpTable(None, &mut sz, false, AF_INET_U32, TCP_TABLE_OWNER_PID_ALL, 0);
        if sz >= size_of::<MIB_TCPTABLE_OWNER_PID>() as u32 && sz < 4 * 1024 * 1024 {
            let mut buf = vec![0u8; sz as usize];
            if GetExtendedTcpTable(Some(buf.as_mut_ptr() as *mut _), &mut sz, false, AF_INET_U32, TCP_TABLE_OWNER_PID_ALL, 0) == 0 {
                let tbl = &*(buf.as_ptr() as *const MIB_TCPTABLE_OWNER_PID);
                let rows = std::slice::from_raw_parts(tbl.table.as_ptr(), tbl.dwNumEntries as usize);
                for r in rows {
                    let port = u16::from_be((r.dwLocalPort & 0xFFFF) as u16);
                    if port > 0 {
                        let list = out.entry(r.dwOwningPid).or_default();
                        if !list.contains(&port) && list.len() < 12 {
                            list.push(port);
                        }
                    }
                }
            }
        }
        // UDP IPv4
        let mut usz = 0u32;
        let _ = GetExtendedUdpTable(None, &mut usz, false, AF_INET_U32, UDP_TABLE_OWNER_PID, 0);
        if usz >= size_of::<MIB_UDPTABLE_OWNER_PID>() as u32 && usz < 4 * 1024 * 1024 {
            let mut buf = vec![0u8; usz as usize];
            if GetExtendedUdpTable(Some(buf.as_mut_ptr() as *mut _), &mut usz, false, AF_INET_U32, UDP_TABLE_OWNER_PID, 0) == 0 {
                let tbl = &*(buf.as_ptr() as *const MIB_UDPTABLE_OWNER_PID);
                let rows = std::slice::from_raw_parts(tbl.table.as_ptr(), tbl.dwNumEntries as usize);
                for r in rows {
                    let port = u16::from_be((r.dwLocalPort & 0xFFFF) as u16);
                    if port > 0 {
                        let list = out.entry(r.dwOwningPid).or_default();
                        if !list.contains(&port) && list.len() < 12 {
                            list.push(port);
                        }
                    }
                }
            }
        }
    }
    out
}

fn total_net_bytes() -> u64 {
    let mut sum = 0u64;
    unsafe {
        let mut tbl: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut tbl).is_ok() && !tbl.is_null() {
            let rows = std::slice::from_raw_parts((*tbl).Table.as_ptr(), (*tbl).NumEntries as usize);
            for r in rows {
                if r.Type != 24 { // skip software loopback
                    sum = sum.saturating_add(r.InOctets).saturating_add(r.OutOctets);
                }
            }
            windows::Win32::NetworkManagement::IpHelper::FreeMibTable(tbl as *const _);
        }
    }
    sum
}

fn read_cpu_name() -> String {
    unsafe {
        let mut hk = Default::default();
        let sub: Vec<u16> = "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0\0".encode_utf16().collect();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(sub.as_ptr()), Some(0), KEY_READ, &mut hk).is_ok() {
            let val: Vec<u16> = "ProcessorNameString\0".encode_utf16().collect();
            let mut buf = [0u16; 128];
            let mut sz = (buf.len() * 2) as u32;
            let ok = RegQueryValueExW(hk, PCWSTR(val.as_ptr()), None, None, Some(buf.as_mut_ptr() as *mut u8), Some(&mut sz)).is_ok();
            let _ = RegCloseKey(hk);
            if ok {
                let s = utf16_z(&buf).trim().to_string();
                if !s.is_empty() {
                    return s;
                }
            }
        }
    }
    "Processor".into()
}

/// Read primary GPU description directly from the Windows Registry (0.05 ms, ZERO DXGI/GPU-driver DLL load!).
fn read_gpu_name() -> String {
    let mut fallback = String::new();
    unsafe {
        let val: Vec<u16> = "DriverDesc\0".encode_utf16().collect();
        for idx in 0..4u32 {
            let path = format!("SYSTEM\\CurrentControlSet\\Control\\Class\\{{4d36e968-e325-11ce-bfc1-08002be10318}}\\{idx:04}\0");
            let sub: Vec<u16> = path.encode_utf16().collect();
            let mut hk = Default::default();
            if RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(sub.as_ptr()), Some(0), KEY_READ, &mut hk).is_ok() {
                let mut buf = [0u16; 128];
                let mut sz = (buf.len() * 2) as u32;
                let ok = RegQueryValueExW(hk, PCWSTR(val.as_ptr()), None, None, Some(buf.as_mut_ptr() as *mut u8), Some(&mut sz)).is_ok();
                let _ = RegCloseKey(hk);
                if ok {
                    let s = utf16_z(&buf).trim().to_string();
                    if !s.is_empty() {
                        if !s.eq_ignore_ascii_case("Microsoft Basic Display Adapter") {
                            return s;
                        }
                        if fallback.is_empty() {
                            fallback = s;
                        }
                    }
                }
            }
        }
    }
    if fallback.is_empty() { "GPU".into() } else { fallback }
}

pub fn enumerate_services() -> Vec<ServiceRow> {
    let mut out = Vec::new();
    unsafe {
        let Ok(scm) = OpenSCManagerW(None, None, SC_MANAGER_ENUMERATE_SERVICE) else {
            return out;
        };
        let mut needed = 0u32;
        let mut count = 0u32;
        let mut resume = 0u32;
        let _ = EnumServicesStatusExW(
            scm,
            SC_ENUM_PROCESS_INFO,
            SERVICE_WIN32,
            SERVICE_STATE_ALL,
            None,
            &mut needed,
            &mut count,
            Some(&mut resume),
            None,
        );
        if needed > 0 && needed < 2 * 1024 * 1024 {
            let mut buf = vec![0u8; needed as usize];
            if EnumServicesStatusExW(
                scm,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                Some(&mut buf),
                &mut needed,
                &mut count,
                Some(&mut resume),
                None,
            )
            .is_ok()
            {
                let entries = std::slice::from_raw_parts(buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, count as usize);
                for e in entries {
                    let name = if !e.lpServiceName.is_null() { e.lpServiceName.to_string().unwrap_or_default() } else { String::new() };
                    let display = if !e.lpDisplayName.is_null() { e.lpDisplayName.to_string().unwrap_or_default() } else { name.clone() };
                    if !name.is_empty() {
                        out.push(ServiceRow {
                            name,
                            display,
                            pid: e.ServiceStatusProcess.dwProcessId,
                            running: e.ServiceStatusProcess.dwCurrentState == SERVICE_RUNNING,
                        });
                    }
                }
            }
        }
        let _ = CloseServiceHandle(scm);
    }
    out.sort_by_key(|a| a.name.to_ascii_lowercase());
    out
}

pub fn end_task(pid: u32) -> bool {
    if pid <= 4 {
        return false;
    }
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
            let ok = TerminateProcess(h, 1).is_ok();
            let _ = CloseHandle(h);
            return ok;
        }
    }
    false
}

pub fn end_tree(pids: &[u32]) -> usize {
    let mut n = 0usize;
    for &pid in pids {
        if end_task(pid) {
            n += 1;
        }
    }
    n
}

pub fn set_efficiency_mode(pid: u32, on: bool) -> bool {
    if pid <= 4 {
        return false;
    }
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_SET_INFORMATION, false, pid) else { return false };
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
        };
        let ok1 = SetProcessInformation(h, ProcessPowerThrottling, &state as *const _ as _, size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32).is_ok();
        let ok2 = SetPriorityClass(
            h,
            if on { IDLE_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS },
        )
        .is_ok();
        let _ = CloseHandle(h);
        ok1 || ok2
    }
}

pub fn set_priority(pid: u32, priority: ProcPriority) -> bool {
    if pid <= 4 {
        return false;
    }
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_SET_INFORMATION, false, pid) else { return false };
        let ok = SetPriorityClass(h, windows::Win32::System::Threading::PROCESS_CREATION_FLAGS(priority.to_class())).is_ok();
        let _ = CloseHandle(h);
        ok
    }
}

pub fn start_service(name: &str) -> bool {
    unsafe {
        let Ok(scm) = OpenSCManagerW(None, None, SC_MANAGER_ENUMERATE_SERVICE) else { return false };
        let n: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let ok = if let Ok(svc) = OpenServiceW(scm, PCWSTR(n.as_ptr()), SERVICE_START) {
            let r = StartServiceW(svc, None).is_ok();
            let _ = CloseServiceHandle(svc);
            r
        } else {
            false
        };
        let _ = CloseServiceHandle(scm);
        ok
    }
}

pub fn stop_service(name: &str) -> bool {
    unsafe {
        let Ok(scm) = OpenSCManagerW(None, None, SC_MANAGER_ENUMERATE_SERVICE) else { return false };
        let n: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let ok = if let Ok(svc) = OpenServiceW(scm, PCWSTR(n.as_ptr()), SERVICE_STOP | SERVICE_QUERY_STATUS) {
            let mut st = Default::default();
            let r = ControlService(svc, SERVICE_CONTROL_STOP, &mut st).is_ok();
            let _ = CloseServiceHandle(svc);
            r
        } else {
            false
        };
        let _ = CloseServiceHandle(scm);
        ok
    }
}

pub fn restart_service(name: &str) -> bool {
    let _ = stop_service(name);
    std::thread::sleep(Duration::from_millis(250));
    start_service(name)
}

pub fn open_file_location(path: &str) {
    if path.trim().is_empty() {
        return;
    }
    let arg: Vec<u16> = format!("/select,\"{path}\"\0").encode_utf16().collect();
    let verb: Vec<u16> = "open\0".encode_utf16().collect();
    let exe: Vec<u16> = "explorer.exe\0".encode_utf16().collect();
    unsafe {
        let _ = ShellExecuteW(None, PCWSTR(verb.as_ptr()), PCWSTR(exe.as_ptr()), PCWSTR(arg.as_ptr()), None, SW_SHOWNORMAL);
    }
}

pub fn relaunch_as_admin() {
    if let Ok(cur) = std::env::current_exe() {
        let verb: Vec<u16> = "runas\0".encode_utf16().collect();
        let path: Vec<u16> = cur.to_string_lossy().encode_utf16().chain(Some(0)).collect();
        unsafe {
            let _ = ShellExecuteW(None, PCWSTR(verb.as_ptr()), PCWSTR(path.as_ptr()), None, None, SW_SHOWNORMAL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_process_info_layout_matches_win64() {
        #[cfg(target_arch = "x86_64")]
        {
            assert_eq!(size_of::<UnicodeString>(), 16);
            assert_eq!(size_of::<SystemProcessInformation>(), 256);
            assert_eq!(std::mem::offset_of!(SystemProcessInformation, working_set_private_size), 0x08);
            assert_eq!(std::mem::offset_of!(SystemProcessInformation, create_time), 0x20);
            assert_eq!(std::mem::offset_of!(SystemProcessInformation, user_time), 0x28);
            assert_eq!(std::mem::offset_of!(SystemProcessInformation, kernel_time), 0x30);
            assert_eq!(std::mem::offset_of!(SystemProcessInformation, image_name), 0x38);
            assert_eq!(std::mem::offset_of!(SystemProcessInformation, unique_process_id), 0x50);
            assert_eq!(std::mem::offset_of!(SystemProcessInformation, working_set_size), 0x90);
            assert_eq!(std::mem::offset_of!(SystemProcessInformation, private_page_count), 0xC8);
            assert_eq!(std::mem::offset_of!(SystemProcessInformation, read_transfer_count), 0xE8);
            assert_eq!(std::mem::offset_of!(SystemProcessInformation, write_transfer_count), 0xF0);
        }
    }

    #[test]
    fn nt_query_reads_current_process_and_system() {
        let mut buf = vec![0u8; INITIAL_NT_BUF_LEN];
        let (idle_nt, procs) = query_nt_processes(&mut buf).expect("NtQuerySystemInformation(5) should succeed");
        assert!(idle_nt > 0, "System Idle Process ticks should be non-zero");
        assert!(!procs.is_empty());

        let my_pid = std::process::id();
        let me = procs.iter().find(|p| p.pid == my_pid).expect("should find current process");
        assert!(me.mem_bytes > 0, "current process should report mem_bytes > 0, got {}", me.mem_bytes);
        assert!(!me.name.is_empty(), "current process should report an image name");

        let sys = procs.iter().find(|p| p.pid == 4).expect("should find PID 4 (System)");
        assert_eq!(friendly_proc_name(&sys.name, ""), "System");
        assert_eq!(friendly_proc_name("MsMpEng.exe", ""), "Windows Defender");
        assert_eq!(friendly_proc_name("MemCompression", ""), "Memory Compression");
        assert_eq!(friendly_proc_name("lumo-shell.exe", ""), "Lumo");
    }

    #[test]
    fn cpu_percentages_reconcile_header_processes_and_interrupts() {
        // Reconciles GetSystemTimes active time with per-process deltas + interrupts gap.
        let (hdr, procs, intr) = compute_cpu_percentages(600, &[(4, 50), (100, 200), (200, 100)], Some((600, 1000)));
        assert!((hdr - 40.0).abs() < 0.01, "expected 40.0%, got {hdr}");
        assert_eq!(procs.len(), 3);
        assert!((procs[0].1 - 5.0).abs() < 0.01);
        assert!((procs[1].1 - 20.0).abs() < 0.01);
        assert!((procs[2].1 - 10.0).abs() < 0.01);
        assert!((intr - 5.0).abs() < 0.01, "expected 5.0% interrupts, got {intr}");
        let sum: f32 = procs.iter().map(|(_, p)| *p).sum::<f32>() + intr;
        assert!((sum - hdr).abs() < 0.05, "sum(procs)+interrupts ({sum}) must match header ({hdr})");

        // Without GetSystemTimes delta, denominator comes purely from NtQuerySystemInformation.
        let (hdr2, procs2, intr2) = compute_cpu_percentages(750, &[(10, 150), (20, 100)], None);
        assert!((hdr2 - 25.0).abs() < 0.01);
        assert_eq!(intr2, 0.0);
        let sum2: f32 = procs2.iter().map(|(_, p)| *p).sum();
        assert!((sum2 - hdr2).abs() < 0.05);

        // Zero deltas produce clean 0.0% without NaN.
        let (hdr0, procs0, intr0) = compute_cpu_percentages(0, &[(4, 0)], Some((0, 0)));
        assert_eq!(hdr0, 0.0);
        assert_eq!(intr0, 0.0);
        assert_eq!(procs0, vec![(4, 0.0)]);
    }

    #[test]
    fn sampler_reads_live_processes_perf_and_services_cleanly() {
        let mut s = TaskMgrSampler::new();
        // First tick establishes baseline -> 0.0% header & rows (no bogus spike on open!).
        let snap1 = s.sample(true, false, true);
        assert!(!snap1.groups.is_empty(), "should discover running processes");
        assert_eq!(snap1.perf.cpu_pct, 0.0, "first baseline tick should report 0.0% CPU");
        assert!(snap1.groups.iter().all(|g| g.cpu_pct == 0.0), "first baseline tick rows should be 0.0%");
        assert!(snap1.groups.iter().any(|g| g.pids.contains(&4)), "should include PID 4 (System)");
        assert!(snap1.perf.mem_total > 0);
        assert!(snap1.perf.processes > 0);
        assert!(snap1.perf.handles > 0);
        assert!(snap1.perf.uptime_secs > 0);
        assert_eq!(snap1.perf.cpu_hist.len(), HIST_LEN);
        assert!(!snap1.services.is_empty(), "should enumerate Windows services");

        // Second tick with include_net = false skips GetIfTable2 and reconciles CPU %.
        std::thread::sleep(Duration::from_millis(40));
        let snap2 = s.sample(false, false, false);
        assert_eq!(snap2.perf.net_bps, 0);
        assert_eq!(snap2.perf.net_pct, 0.0);
        let group_cpu_sum: f32 = snap2.groups.iter().map(|g| g.cpu_pct).sum();
        assert!(
            (group_cpu_sum - snap2.perf.cpu_pct).abs() <= 1.0,
            "group CPU sum ({group_cpu_sum:.2}%) should reconcile with header ({:.2}%)",
            snap2.perf.cpu_pct
        );

        // `:port` filter matching works accurately
        let g = ProcessGroup {
            key: "dev".into(),
            name: "Node Dev".into(),
            exe: "node.exe".into(),
            icon_key: "node.exe".into(),
            is_app: true,
            cpu_pct: 1.2,
            mem_bytes: 50_000_000,
            disk_bps: 0,
            gpu_pct: 0.0,
            pids: vec![1234],
            children: vec![ProcessRow {
                pid: 1234,
                name: "node.exe".into(),
                exe: "node.exe".into(),
                icon_key: "node.exe".into(),
                cpu_pct: 1.2,
                mem_bytes: 50_000_000,
                disk_bps: 0,
                gpu_pct: 0.0,
                is_app: true,
                priority: ProcPriority::Normal,
                efficiency: false,
                ports: vec![3000, 8080],
                status: "Running",
            }],
        };
        assert!(g.matches("node"));
        assert!(g.matches(":3000"));
        assert!(!g.matches(":9999"));
    }
}
