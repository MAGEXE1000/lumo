//! Connection, Wi-Fi networks, Bluetooth.
use crate::Post;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Devices::Bluetooth::*;
use windows::Devices::Enumeration::*;
use windows::Devices::Radios::*;
use windows::Networking::Connectivity::*;
use windows::Win32::Foundation::*;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::WiFi::*;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct WifiDetails {
    pub ssid: String,
    /// 0–100.
    pub signal_pct: u32,
    /// `"2.4 GHz"`, `"5 GHz"`, `"6 GHz"`, or empty if unknown.
    pub band: String,
    /// Wi-Fi channel number (0 if unknown).
    pub channel: u32,
    /// Receive link speed in Mbps.
    pub rx_mbps: u32,
    /// Transmit link speed in Mbps.
    pub tx_mbps: u32,
    /// Human-friendly security label (`"WPA3"`, `"WPA2"`, `"WPA"`, `"Open"`, etc.).
    pub security: String,
    /// Local IPv4 address of the Wi-Fi adapter (e.g. `"192.168.1.42"`).
    pub ipv4: String,
    /// Wi-Fi generation string (e.g. `"Wi-Fi 7 (802.11be)"`, `"Wi-Fi 6 (802.11ax)"`, `"Wi-Fi 5 (802.11ac)"`, `"Wi-Fi 4 (802.11n)"`).
    pub wifi_gen: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Wifi {
    pub ssid: String,
    /// 0–100.
    pub signal: u32,
    pub secure: bool,
    pub known: bool,
    pub connected: bool,
    /// What Windows calls it; not always the name of the network.
    pub profile: String,
    /// `"2.4 GHz"`, `"5 GHz"`, `"6 GHz"`, or empty if unknown.
    pub band: String,
    /// Human-friendly security label (`"WPA3"`, `"WPA2"`, `"WPA"`, `"Open"`, etc.).
    pub security: String,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Bluetooth {
    pub name: String,
    pub connected: bool,
    pub battery: Option<u8>,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Net {
    pub online: bool,
    /// Name of the connection; the network's name on Wi-Fi.
    pub name: String,
    pub wireless: bool,
    /// 0–4.
    pub bars: u8,
    /// `None`: this computer has no such radio.
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    pub networks: Vec<Wifi>,
    pub scanning: bool,
    /// Windows wants the location permission before it lists networks.
    pub blocked: bool,
    /// The network that could not be joined last time.
    pub failed: Option<String>,
    pub devices: Vec<Bluetooth>,
    /// Rich live details for the currently connected Wi-Fi network, if connected.
    pub details: Option<WifiDetails>,
}
#[derive(Clone, Debug)]
pub enum Cmd {
    Refresh,
    /// Look around for Wi-Fi networks.
    Scan,
    Scanned(Instant),
    /// List paired Bluetooth devices.
    Devices,
    WifiPower(bool),
    BluetoothPower(bool),
    Connect(String, Option<String>),
    /// See whether joining this network has worked; so many looks are left, and whether to forget on failure.
    Check(String, u8, bool),
    Disconnect,
}

fn radio(kind: RadioKind) -> Option<Radio> {
    Radio::GetRadiosAsync().ok()?.join().ok()?.into_iter().find(|r| r.Kind().is_ok_and(|k| k == kind))
}
/// Query both Wi-Fi and Bluetooth radio states in a single WinRT call (2× faster than separate calls).
fn radios_state() -> (Option<bool>, Option<bool>) {
    let Ok(list) = Radio::GetRadiosAsync().and_then(|a| a.join()) else {
        return (None, None);
    };
    let (mut wifi, mut bt) = (None, None);
    for r in list {
        match r.Kind() {
            Ok(RadioKind::WiFi) => wifi = Some(r.State().is_ok_and(|s| s == RadioState::On)),
            Ok(RadioKind::Bluetooth) => bt = Some(r.State().is_ok_and(|s| s == RadioState::On)),
            _ => {}
        }
    }
    (wifi, bt)
}
fn power(kind: RadioKind, on: bool) {
    let _ = Radio::RequestAccessAsync().and_then(|a| a.join());
    if let Some(r) = radio(kind) {
        let _ = r.SetStateAsync(if on { RadioState::On } else { RadioState::Off }).and_then(|a| a.join());
    }
}

fn auth_type_label(auth: NetworkAuthenticationType) -> &'static str {
    match auth {
        NetworkAuthenticationType::None | NetworkAuthenticationType::Open80211 => "Open",
        NetworkAuthenticationType::RsnaPsk => "WPA2",
        NetworkAuthenticationType::Rsna => "WPA2-Enterprise",
        NetworkAuthenticationType::WpaPsk => "WPA",
        NetworkAuthenticationType::Wpa => "WPA-Enterprise",
        NetworkAuthenticationType::Wpa3Sae => "WPA3",
        NetworkAuthenticationType::Wpa3 | NetworkAuthenticationType::Wpa3Enterprise => "WPA3-Enterprise",
        NetworkAuthenticationType::SharedKey80211 => "WEP",
        _ => "",
    }
}

/// Read `(rx_mbps, tx_mbps, ipv4)` directly from `GetIfTable2` + `GetIpAddrTable` for an adapter GUID.
/// Works without Windows Location permissions and completes in < 0.2 ms.
fn adapter_link_and_ipv4(interface: &GUID) -> (u32, u32, String) {
    unsafe {
        let mut if_table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut if_table).is_err() || if_table.is_null() {
            return (0, 0, String::new());
        }
        let rows = std::slice::from_raw_parts((*if_table).Table.as_ptr(), (*if_table).NumEntries as usize);
        let found = rows
            .iter()
            .find(|r| r.InterfaceGuid == *interface)
            .map(|r| (r.InterfaceIndex, (r.ReceiveLinkSpeed / 1_000_000) as u32, (r.TransmitLinkSpeed / 1_000_000) as u32));
        FreeMibTable(if_table as _);
        let Some((index, rx_mbps, tx_mbps)) = found else {
            return (0, 0, String::new());
        };
        let mut size = 0u32;
        let _ = GetIpAddrTable(None, &mut size, false);
        if size < size_of::<MIB_IPADDRTABLE>() as u32 {
            return (rx_mbps, tx_mbps, String::new());
        }
        let mut buf = vec![0u8; size as usize];
        if GetIpAddrTable(Some(buf.as_mut_ptr() as *mut MIB_IPADDRTABLE), &mut size, false) != 0 {
            return (rx_mbps, tx_mbps, String::new());
        }
        let table = &*(buf.as_ptr() as *const MIB_IPADDRTABLE);
        let entries = std::slice::from_raw_parts(table.table.as_ptr(), table.dwNumEntries as usize);
        let mut fallback = String::new();
        for row in entries {
            if row.dwIndex != index || row.dwAddr == 0 {
                continue;
            }
            let b = row.dwAddr.to_ne_bytes();
            if b[0] == 127 {
                continue;
            }
            let ip = format_ipv4(row.dwAddr);
            if b[0] == 169 && b[1] == 254 {
                if fallback.is_empty() {
                    fallback = ip;
                }
            } else {
                return (rx_mbps, tx_mbps, ip);
            }
        }
        (rx_mbps, tx_mbps, fallback)
    }
}

/// Build connected Wi-Fi details from WinRT `ConnectionProfile` + Win32 `IpHelper` whenever
/// `WlanQueryInterface(current_connection)` is denied by Windows Location privacy policy.
fn fallback_wifi_details(net: &Net) -> Option<WifiDetails> {
    if !net.wireless || net.name.is_empty() {
        return None;
    }
    let p = NetworkInformation::GetInternetConnectionProfile().ok()?;
    if !p.IsWlanConnectionProfile().unwrap_or(false) {
        return None;
    }
    let ssid = p.ProfileName().map(|s| s.to_string()).unwrap_or_else(|_| net.name.clone());
    if ssid.is_empty() {
        return None;
    }
    let bars = p.GetSignalBars().and_then(|b| b.Value()).unwrap_or(net.bars).min(4);
    let signal_pct = match bars {
        4 => 100,
        3 => 75,
        2 => 50,
        1 => 25,
        _ => 0,
    };
    let security = p
        .NetworkSecuritySettings()
        .and_then(|s| s.NetworkAuthenticationType())
        .map(auth_type_label)
        .unwrap_or("")
        .to_string();
    let guid = p.NetworkAdapter().and_then(|a| a.NetworkAdapterId()).ok();
    let (rx_mbps, tx_mbps, ipv4) = guid.as_ref().map(adapter_link_and_ipv4).unwrap_or_default();
    // Try querying channel number directly even if `current_connection` was gated.
    let (channel, band) = Wlan::open()
        .and_then(|w| w.channel_and_band())
        .unwrap_or_else(|| (0, String::new()));
    let wifi_gen = netsh_connected_wifi_gen(&ssid);
    Some(WifiDetails { ssid, signal_pct, band, channel, rx_mbps, tx_mbps, security, ipv4, wifi_gen })
}

fn wifi_gen_from_phy(phy: DOT11_PHY_TYPE) -> &'static str {
    match phy.0 {
        10 => "Wi-Fi 7 (802.11be)",
        9 => "Wi-Fi 6 (802.11ax)",
        8 => "Wi-Fi 5 (802.11ac)",
        7 => "Wi-Fi 4 (802.11n)",
        6 => "802.11g",
        4 => "802.11a",
        5 => "802.11b",
        _ => "",
    }
}

/// Map a `netsh` radio type token (e.g. `"802.11ax"`, `"802.11ac"`, `"802.11be"`, `"802.11n"`)
/// into a human-friendly Wi-Fi generation label.
pub fn wifi_gen_from_radio(radio: &str) -> &'static str {
    let low = radio.to_ascii_lowercase();
    if low.contains("802.11be") || low.contains("wi-fi 7") {
        "Wi-Fi 7 (802.11be)"
    } else if low.contains("802.11ax") || low.contains("wi-fi 6") {
        "Wi-Fi 6 (802.11ax)"
    } else if low.contains("802.11ac") || low.contains("wi-fi 5") {
        "Wi-Fi 5 (802.11ac)"
    } else if low.contains("802.11n") || low.contains("wi-fi 4") {
        "Wi-Fi 4 (802.11n)"
    } else if low.contains("802.11g") {
        "802.11g"
    } else if low.contains("802.11a") {
        "802.11a"
    } else if low.contains("802.11b") {
        "802.11b"
    } else {
        ""
    }
}

fn netsh_connected_wifi_gen(ssid: &str) -> String {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Ok(out) = std::process::Command::new("netsh")
        .args(["wlan", "show", "interfaces"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return String::new();
    };
    if !out.status.success() {
        return String::new();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let _ = ssid;
    for raw in text.lines() {
        if let Some((_, rhs)) = raw.split_once(':') {
            let g = wifi_gen_from_radio(rhs.trim());
            if !g.is_empty() {
                return g.to_string();
            }
        }
    }
    String::new()
}

fn status(n: &mut Net) {
    (n.online, n.name, n.wireless, n.bars) = (false, String::new(), false, 0);
    let Ok(p) = NetworkInformation::GetInternetConnectionProfile() else { return };
    n.online = p.GetNetworkConnectivityLevel().is_ok_and(|l| l == NetworkConnectivityLevel::InternetAccess);
    n.wireless = p.IsWlanConnectionProfile().unwrap_or(false);
    n.name = p.ProfileName().map(|s| s.to_string()).unwrap_or_default();
    n.bars = p.GetSignalBars().and_then(|b| b.Value()).unwrap_or(4).min(4);
}

fn band_from_freq_khz(freq_khz: u32) -> &'static str {
    match freq_khz {
        2_400_000..=2_500_000 => "2.4 GHz",
        4_900_000..=5_925_000 => "5 GHz",
        5_925_001..=7_200_000 => "6 GHz",
        _ => "",
    }
}

fn channel_from_freq_khz(freq_khz: u32) -> u32 {
    match freq_khz {
        2_412_000..=2_472_000 => (freq_khz - 2_407_000) / 5_000,
        2_484_000 => 14,
        5_160_000..=5_885_000 => (freq_khz - 5_000_000) / 5_000,
        5_955_000..=7_115_000 => (freq_khz - 5_950_000) / 5_000,
        _ => 0,
    }
}

fn band_from_channel(channel: u32) -> &'static str {
    match channel {
        1..=14 => "2.4 GHz",
        32..=177 => "5 GHz",
        _ => "",
    }
}

fn auth_label(security_enabled: bool, auth: DOT11_AUTH_ALGORITHM) -> &'static str {
    if !security_enabled || auth == DOT11_AUTH_ALGO_80211_OPEN {
        return "Open";
    }
    match auth {
        DOT11_AUTH_ALGO_WPA3_SAE => "WPA3",
        DOT11_AUTH_ALGO_WPA3 | DOT11_AUTH_ALGO_WPA3_ENT => "WPA3-Enterprise",
        DOT11_AUTH_ALGO_RSNA_PSK => "WPA2",
        DOT11_AUTH_ALGO_RSNA => "WPA2-Enterprise",
        DOT11_AUTH_ALGO_WPA_PSK => "WPA",
        DOT11_AUTH_ALGO_WPA => "WPA-Enterprise",
        DOT11_AUTH_ALGO_80211_SHARED_KEY => "WEP",
        _ => "Secured",
    }
}

fn format_ipv4(addr: u32) -> String {
    let b = addr.to_ne_bytes();
    format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3])
}

/// Resolve the local IPv4 address for a specific Windows interface GUID using `IpHelper`
/// (zero WinSock dependency, < 0.2 ms).
fn interface_ipv4(interface: &GUID) -> String {
    adapter_link_and_ipv4(interface).2
}
struct Entry {
    wifi: Wifi,
    auth: DOT11_AUTH_ALGORITHM,
    cipher: DOT11_CIPHER_ALGORITHM,
}
struct Wlan {
    handle: HANDLE,
    interface: GUID,
}
impl Wlan {
    fn open() -> Option<Wlan> {
        unsafe {
            let (mut v, mut h) = (0, HANDLE::default());
            if WlanOpenHandle(2, None, &mut v, &mut h) != 0 {
                return None;
            }
            let mut l = std::ptr::null_mut();
            let mut w = Wlan { handle: h, interface: GUID::zeroed() };
            if WlanEnumInterfaces(h, None, &mut l) != 0 || l.is_null() {
                return None;
            }
            let ifaces = std::slice::from_raw_parts((*l).InterfaceInfo.as_ptr(), (*l).dwNumberOfItems as usize);
            let picked = ifaces
                .iter()
                .find(|i| i.isState == wlan_interface_state_connected)
                .or_else(|| ifaces.iter().find(|i| i.isState != wlan_interface_state_not_ready))
                .or_else(|| ifaces.first())
                .map(|i| i.InterfaceGuid);
            WlanFreeMemory(l as _);
            picked.map(|interface| {
                w.interface = interface;
                w
            })
        }
    }
    fn entries(&self) -> std::result::Result<Vec<Entry>, u32> {
        let bss_bands = self.bss_band_map();
        unsafe {
            let mut l = std::ptr::null_mut();
            let r = WlanGetAvailableNetworkList(self.handle, &self.interface, 0, None, &mut l);
            if r != 0 || l.is_null() {
                return Err(r);
            }
            let mut out: Vec<Entry> = vec![];
            for n in std::slice::from_raw_parts((*l).Network.as_ptr(), (*l).dwNumberOfItems as usize) {
                let s = &n.dot11Ssid;
                let ssid = String::from_utf8_lossy(&s.ucSSID[..(s.uSSIDLength as usize).min(32)]).into_owned();
                if ssid.is_empty() {
                    continue;
                }
                let secure = n.bSecurityEnabled.as_bool();
                let security = auth_label(secure, n.dot11DefaultAuthAlgorithm).to_string();
                let band = bss_bands.get(&ssid.to_ascii_lowercase()).cloned().unwrap_or_default();
                let w = Wifi {
                    ssid,
                    signal: n.wlanSignalQuality,
                    secure,
                    known: n.dwFlags & 2 != 0,
                    connected: n.dwFlags & 1 != 0,
                    profile: crate::util::text(&n.strProfileName),
                    band,
                    security,
                };
                match out.iter_mut().find(|o| o.wifi.ssid == w.ssid) {
                    Some(o) => {
                        if (!o.wifi.secure && w.secure) || (w.secure == o.wifi.secure && w.signal > o.wifi.signal) {
                            o.auth = n.dot11DefaultAuthAlgorithm;
                            o.cipher = n.dot11DefaultCipherAlgorithm;
                            o.wifi.security = w.security;
                        }
                        o.wifi.signal = o.wifi.signal.max(w.signal);
                        o.wifi.known |= w.known;
                        // Two different ones can have the same name. Better to ask for a password in vain.
                        o.wifi.secure |= w.secure;
                        if o.wifi.profile.is_empty() {
                            o.wifi.profile = w.profile;
                        }
                        if band_rank(&w.band) > band_rank(&o.wifi.band) {
                            o.wifi.band = w.band;
                        }
                        o.wifi.connected |= w.connected;
                    }
                    None => out.push(Entry { wifi: w, auth: n.dot11DefaultAuthAlgorithm, cipher: n.dot11DefaultCipherAlgorithm }),
                }
            }
            WlanFreeMemory(l as _);
            out.sort_by_key(|e| (!e.wifi.connected, !e.wifi.known, std::cmp::Reverse(e.wifi.signal)));
            Ok(out)
        }
    }
    /// Saved Wi-Fi profile names on this interface (`WlanGetProfileList` works without Location permission).
    fn saved_profiles(&self) -> Vec<String> {
        unsafe {
            let mut ptr: *mut WLAN_PROFILE_INFO_LIST = std::ptr::null_mut();
            if WlanGetProfileList(self.handle, &self.interface, None, &mut ptr) != 0 || ptr.is_null() {
                return vec![];
            }
            let items = std::slice::from_raw_parts((*ptr).ProfileInfo.as_ptr(), (*ptr).dwNumberOfItems as usize);
            let out: Vec<String> = items
                .iter()
                .map(|p| crate::util::text(&p.strProfileName))
                .filter(|s| !s.is_empty())
                .collect();
            WlanFreeMemory(ptr as _);
            out
        }
    }
    /// Map lowercase SSID -> best band (`"6 GHz"` > `"5 GHz"` > `"2.4 GHz"`) from `WlanGetNetworkBssList`.
    fn bss_band_map(&self) -> std::collections::HashMap<String, String> {
        let mut map = std::collections::HashMap::<String, String>::new();
        unsafe {
            let mut ptr: *mut WLAN_BSS_LIST = std::ptr::null_mut();
            if WlanGetNetworkBssList(self.handle, &self.interface, None, dot11_BSS_type_any, false, None, &mut ptr) != 0 || ptr.is_null() {
                return map;
            }
            let entries = std::slice::from_raw_parts((*ptr).wlanBssEntries.as_ptr(), (*ptr).dwNumberOfItems as usize);
            for b in entries {
                let s = &b.dot11Ssid;
                let ssid = String::from_utf8_lossy(&s.ucSSID[..(s.uSSIDLength as usize).min(32)]).trim().to_ascii_lowercase();
                if ssid.is_empty() {
                    continue;
                }
                let band = band_from_freq_khz(b.ulChCenterFrequency);
                if band.is_empty() {
                    continue;
                }
                if map.get(&ssid).is_none_or(|cur| band_rank(band) > band_rank(cur)) {
                    map.insert(ssid, band.to_string());
                }
            }
            WlanFreeMemory(ptr as _);
        }
        map
    }
    /// Fallback scan directly from `WlanGetNetworkBssList` when `WlanGetAvailableNetworkList` returns empty/denied.
    fn bss_fallback(&self, connected_ssid: &str, saved: &[String]) -> Vec<Wifi> {
        let mut out: Vec<Wifi> = Vec::new();
        unsafe {
            let mut ptr: *mut WLAN_BSS_LIST = std::ptr::null_mut();
            if WlanGetNetworkBssList(self.handle, &self.interface, None, dot11_BSS_type_any, false, None, &mut ptr) != 0 || ptr.is_null() {
                return out;
            }
            let entries = std::slice::from_raw_parts((*ptr).wlanBssEntries.as_ptr(), (*ptr).dwNumberOfItems as usize);
            for b in entries {
                let s = &b.dot11Ssid;
                let ssid = String::from_utf8_lossy(&s.ucSSID[..(s.uSSIDLength as usize).min(32)]).trim().to_string();
                if ssid.is_empty() {
                    continue;
                }
                let band = band_from_freq_khz(b.ulChCenterFrequency).to_string();
                let signal = b.uLinkQuality.min(100);
                // IEEE 802.11 Privacy bit (bit 4 = 0x0010) in capability information field.
                let secure = (b.usCapabilityInformation & 0x0010) != 0;
                let known_profile = saved.iter().find(|p| p.eq_ignore_ascii_case(&ssid)).cloned();
                let known = known_profile.is_some();
                let connected = !connected_ssid.is_empty() && ssid.eq_ignore_ascii_case(connected_ssid);
                let security = if secure { "WPA2".to_string() } else { "Open".to_string() };
                merge_wifi(
                    &mut out,
                    Wifi {
                        ssid,
                        signal,
                        secure,
                        known,
                        connected,
                        profile: known_profile.unwrap_or_default(),
                        band,
                        security,
                    },
                );
            }
            WlanFreeMemory(ptr as _);
        }
        out.sort_by_key(|w| (!w.connected, !w.known, std::cmp::Reverse(w.signal)));
        out
    }
    fn channel_and_band(&self) -> Option<(u32, String)> {
        unsafe {
            let (mut csize, mut cptr) = (0u32, std::ptr::null_mut());
            if WlanQueryInterface(self.handle, &self.interface, wlan_intf_opcode_channel_number, None, &mut csize, &mut cptr, None) == 0 && !cptr.is_null() && csize >= 4 {
                let ch = *(cptr as *const u32);
                WlanFreeMemory(cptr);
                return (ch > 0).then(|| (ch, band_from_channel(ch).to_string()));
            }
            None
        }
    }
    /// Populate `net.details` and `net.networks`, falling back seamlessly to BSS / `netsh` +
    /// saved profiles when Windows 11 Location privacy blocks `WlanGetAvailableNetworkList`.
    fn read(&self, net: &mut Net) {
        net.details = self.details().or_else(|| fallback_wifi_details(net));
        let connected_ssid = net.details.as_ref().map(|d| d.ssid.as_str()).unwrap_or(&net.name).to_string();
        match self.list() {
            Ok(mut l) => {
                // If WlanGetAvailableNetworkList returned 0 or only the connected network while
                // netsh/BSS can see more nearby networks, merge them immediately.
                if l.iter().filter(|w| !w.connected).count() == 0 {
                    let saved = self.saved_profiles();
                    for w in self.bss_fallback(&connected_ssid, &saved) {
                        merge_wifi(&mut l, w);
                    }
                    if l.iter().filter(|w| !w.connected).count() == 0 {
                        for w in netsh_networks(&connected_ssid, &saved) {
                            merge_wifi(&mut l, w);
                        }
                    }
                    l.sort_by_key(|w| (!w.connected, !w.known, std::cmp::Reverse(w.signal)));
                }
                net.networks = l;
                net.blocked = false;
            }
            Err(e) => {
                // Windows 11 24H2 Location privacy often returns ERROR_ACCESS_DENIED (5) for
                // unsigned desktop apps calling WlanGetAvailableNetworkList, while `netsh` and
                // `WlanGetProfileList` still succeed cleanly. Fall back seamlessly!
                let saved = self.saved_profiles();
                let mut fallback = self.bss_fallback(&connected_ssid, &saved);
                if fallback.iter().filter(|w| !w.connected).count() == 0 {
                    for w in netsh_networks(&connected_ssid, &saved) {
                        merge_wifi(&mut fallback, w);
                    }
                }
                if !fallback.is_empty() {
                    fallback.sort_by_key(|w| (!w.connected, !w.known, std::cmp::Reverse(w.signal)));
                    net.networks = fallback;
                    net.blocked = false;
                } else {
                    net.blocked = e == ERROR_ACCESS_DENIED.0;
                }
            }
        }
    }
    /// Query live details of the currently connected Wi-Fi link (band, channel, Rx/Tx Mbps, security, IPv4).
    fn details(&self) -> Option<WifiDetails> {
        unsafe {
            let mut size = 0u32;
            let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            let mut value_type = WLAN_OPCODE_VALUE_TYPE::default();
            if WlanQueryInterface(self.handle, &self.interface, wlan_intf_opcode_current_connection, None, &mut size, &mut ptr, Some(&mut value_type)) != 0 || ptr.is_null() {
                return None;
            }
            let conn = *(ptr as *const WLAN_CONNECTION_ATTRIBUTES);
            WlanFreeMemory(ptr);
            if conn.isState != wlan_interface_state_connected {
                return None;
            }
            let assoc = &conn.wlanAssociationAttributes;
            let raw_ssid = &assoc.dot11Ssid;
            let ssid = String::from_utf8_lossy(&raw_ssid.ucSSID[..(raw_ssid.uSSIDLength as usize).min(32)]).into_owned();
            if ssid.is_empty() {
                return None;
            }
            let signal_pct = assoc.wlanSignalQuality.min(100);
            let rx_mbps = (assoc.ulRxRate + 500) / 1000;
            let tx_mbps = (assoc.ulTxRate + 500) / 1000;
            let sec = &conn.wlanSecurityAttributes;
            let security = auth_label(sec.bSecurityEnabled.as_bool(), sec.dot11AuthAlgorithm).to_string();

            // Prefer exact center frequency from the connected AP's BSS entry (distinguishes 6 GHz vs 2.4 GHz).
            let mut freq_khz = 0u32;
            let mut bss_ptr: *mut WLAN_BSS_LIST = std::ptr::null_mut();
            if WlanGetNetworkBssList(self.handle, &self.interface, Some(&assoc.dot11Ssid), assoc.dot11BssType, sec.bSecurityEnabled.as_bool(), None, &mut bss_ptr) == 0 && !bss_ptr.is_null() {
                let entries = std::slice::from_raw_parts((*bss_ptr).wlanBssEntries.as_ptr(), (*bss_ptr).dwNumberOfItems as usize);
                if let Some(hit) = entries.iter().find(|b| b.dot11Bssid == assoc.dot11Bssid).or_else(|| entries.first()) {
                    freq_khz = hit.ulChCenterFrequency;
                }
                WlanFreeMemory(bss_ptr as _);
            }

            let mut channel = channel_from_freq_khz(freq_khz);
            if channel == 0 {
                let (mut csize, mut cptr) = (0u32, std::ptr::null_mut());
                if WlanQueryInterface(self.handle, &self.interface, wlan_intf_opcode_channel_number, None, &mut csize, &mut cptr, None) == 0 && !cptr.is_null() && csize >= 4 {
                    channel = *(cptr as *const u32);
                    WlanFreeMemory(cptr);
                }
            }
            let band = {
                let b = band_from_freq_khz(freq_khz);
                if !b.is_empty() { b } else { band_from_channel(channel) }
            }
            .to_string();
            let ipv4 = interface_ipv4(&self.interface);
            let mut wifi_gen = wifi_gen_from_phy(assoc.dot11PhyType).to_string();
            if wifi_gen.is_empty() {
                wifi_gen = netsh_connected_wifi_gen(&ssid);
            }

            Some(WifiDetails { ssid, signal_pct, band, channel, rx_mbps, tx_mbps, security, ipv4, wifi_gen })
        }
    }
    fn list(&self) -> std::result::Result<Vec<Wifi>, u32> {
        self.entries().map(|v| v.into_iter().map(|e| e.wifi).collect())
    }
    /// `Some(forget_on_fail)` when a connection attempt started.
    fn connect(&self, ssid: &str, password: Option<&str>) -> Option<bool> {
        let entries = self.entries().unwrap_or_default();
        let saved = self.saved_profiles();
        let (known, secure, profile, auth, cipher) = if let Some(e) = entries.iter().find(|e| e.wifi.ssid == ssid) {
            (e.wifi.known, e.wifi.secure, e.wifi.profile.clone(), e.auth, e.cipher)
        } else {
            let found = netsh_networks("", &saved).into_iter().find(|w| w.ssid == ssid);
            let prof = saved.iter().find(|p| p.eq_ignore_ascii_case(ssid)).cloned().unwrap_or_default();
            let known = !prof.is_empty();
            let sec_str = found.as_ref().map(|w| w.security.as_str()).unwrap_or("WPA2");
            let secure = found.as_ref().is_none_or(|w| w.secure);
            let auth = if !secure {
                DOT11_AUTH_ALGO_80211_OPEN
            } else if sec_str.starts_with("WPA3") {
                DOT11_AUTH_ALGO_WPA3_SAE
            } else if sec_str == "WPA" {
                DOT11_AUTH_ALGO_WPA_PSK
            } else {
                DOT11_AUTH_ALGO_RSNA_PSK
            };
            let cipher = if secure { DOT11_CIPHER_ALGO_CCMP } else { DOT11_CIPHER_ALGO_NONE };
            if found.is_none() && !known {
                return None;
            }
            (known, secure, prof, auth, cipher)
        };
        let save = |xml: String, replace: bool| unsafe {
            let mut why = 0;
            WlanSetProfile(self.handle, &self.interface, 0, &HSTRING::from(xml), None, replace, None, &mut why) == 0
        };
        let (name, forget_on_fail) = match password {
            Some(p) => {
                let xml = profile_for(ssid, p, auth, cipher)?;
                if !save(xml, true) {
                    return None;
                }
                (ssid, !known)
            }
            None if known => (profile.as_str(), false),
            None if !secure => {
                let xml = profile_for(ssid, "", auth, cipher)?;
                if !save(xml, false) {
                    return None;
                }
                (ssid, false)
            }
            None => return None,
        };
        let name = HSTRING::from(name);
        let c = WLAN_CONNECTION_PARAMETERS { wlanConnectionMode: wlan_connection_mode_profile, strProfile: PCWSTR(name.as_ptr()), dot11BssType: dot11_BSS_type_any, ..Default::default() };
        if unsafe { WlanConnect(self.handle, &self.interface, &c, None) } != 0 {
            if forget_on_fail {
                self.forget(ssid);
            }
            return None;
        }
        Some(forget_on_fail)
    }
    fn forget(&self, profile: &str) {
        unsafe {
            WlanDeleteProfile(self.handle, &self.interface, &HSTRING::from(profile), None);
        }
    }
}
impl Drop for Wlan {
    fn drop(&mut self) {
        unsafe {
            WlanCloseHandle(self.handle, None);
        }
    }
}

// WlanScan returns before Windows has a new list. Keep the handle until the
// answer, without holding up requests to join a network or switch Wi-Fi off.
struct Scan {
    // Dropped first: WlanCloseHandle waits for callbacks using `notice`.
    wlan: Wlan,
    notice: Arc<Notice>,
}
struct Notice {
    interface: GUID,
    until: Instant,
    tx: Sender<Cmd>,
}
unsafe extern "system" fn scanned(data: *mut L2_NOTIFICATION_DATA, context: *mut std::ffi::c_void) {
    let (Some(d), Some(n)) = (unsafe { data.as_ref() }, unsafe { context.cast::<Notice>().as_ref() }) else { return };
    if d.NotificationSource != WLAN_NOTIFICATION_SOURCE_ACM || d.InterfaceGuid != n.interface {
        return;
    }
    let code = WLAN_NOTIFICATION_ACM(d.NotificationCode as i32);
    if code == wlan_notification_acm_scan_complete || code == wlan_notification_acm_scan_fail {
        let _ = n.tx.send(Cmd::Scanned(n.until));
    }
}
impl Scan {
    fn start(wlan: Wlan, tx: Sender<Cmd>) -> Option<Self> {
        let notice = Arc::new(Notice { interface: wlan.interface, until: Instant::now() + Duration::from_secs(4), tx });
        let scan = Self { wlan, notice };
        let w = &scan.wlan;
        unsafe {
            // If notifications are unavailable the deadline still gives us one fresh read.
            WlanRegisterNotification(w.handle, WLAN_NOTIFICATION_SOURCE_ACM, false, Some(scanned), Some(Arc::as_ptr(&scan.notice).cast()), None, None);
            (WlanScan(w.handle, &w.interface, None, None, None) == 0).then_some(scan)
        }
    }
    fn next(rx: &Receiver<Cmd>, until: Option<Instant>) -> Option<Cmd> {
        let Some(until) = until else { return rx.recv().ok() };
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(c) => Some(c),
            Err(RecvTimeoutError::Timeout) => Some(Cmd::Scanned(until)),
            Err(RecvTimeoutError::Disconnected) => None,
        }
    }
}

fn profile_for(ssid: &str, password: &str, auth: DOT11_AUTH_ALGORITHM, cipher: DOT11_CIPHER_ALGORITHM) -> Option<String> {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let enc = if cipher == DOT11_CIPHER_ALGO_TKIP { "TKIP" } else { "AES" };
    let (auth_name, enc_name, mode, has_key) = match auth {
        DOT11_AUTH_ALGO_80211_OPEN => ("open", "none", "manual", false),
        DOT11_AUTH_ALGO_WPA3_SAE => ("WPA3SAE", "AES", "auto", true),
        DOT11_AUTH_ALGO_RSNA_PSK => ("WPA2PSK", enc, "auto", true),
        DOT11_AUTH_ALGO_WPA_PSK => ("WPAPSK", enc, "auto", true),
        _ => return None,
    };
    if has_key && password.is_empty() {
        return None;
    }
    let key = if has_key { format!("<sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>", esc(password)) } else { String::new() };
    // Anybody can put up an open network with the same name, so those are never joined unasked.
    let s = esc(ssid);
    Some(format!("<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{s}</name><SSIDConfig><SSID><name>{s}</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>{mode}</connectionMode><MSM><security><authEncryption><authentication>{auth_name}</authentication><encryption>{enc_name}</encryption><useOneX>false</useOneX></authEncryption>{key}</security></MSM></WLANProfile>"))
}

fn band_rank(b: &str) -> u8 {
    match b {
        "6 GHz" => 3,
        "5 GHz" => 2,
        "2.4 GHz" => 1,
        _ => 0,
    }
}

fn merge_wifi(out: &mut Vec<Wifi>, w: Wifi) {
    if w.ssid.is_empty() {
        return;
    }
    if let Some(o) = out.iter_mut().find(|o| o.ssid == w.ssid) {
        if w.signal > o.signal {
            o.signal = w.signal;
            if !w.security.is_empty() {
                o.security = w.security;
            }
        }
        o.known |= w.known;
        o.secure |= w.secure;
        o.connected |= w.connected;
        if o.profile.is_empty() && !w.profile.is_empty() {
            o.profile = w.profile;
        }
        if band_rank(&w.band) > band_rank(&o.band) {
            o.band = w.band;
        }
    } else {
        out.push(w);
    }
}

/// Run hidden (`CREATE_NO_WINDOW`) `netsh wlan show networks mode=bssid` and parse visible SSIDs.
/// Works reliably even when Windows 11 24H2 Location policy blocks unsigned `WlanGetAvailableNetworkList`.
fn netsh_networks(connected_ssid: &str, saved: &[String]) -> Vec<Wifi> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Ok(out) = std::process::Command::new("netsh")
        .args(["wlan", "show", "networks", "mode=bssid"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return vec![];
    };
    if !out.status.success() {
        return vec![];
    }
    parse_netsh_networks(&String::from_utf8_lossy(&out.stdout), connected_ssid, saved)
}

/// Locale-resilient parser for `netsh wlan show networks mode=bssid` output (handles English,
/// Spanish, German, French, etc. by matching SSID/BSSID tokens, `%` signal lines, `GHz` bands,
/// and authentication keywords).
pub fn parse_netsh_networks(text: &str, connected_ssid: &str, saved: &[String]) -> Vec<Wifi> {
    let mut out: Vec<Wifi> = Vec::new();
    let mut cur_ssid = String::new();
    let mut cur_signal = 0u32;
    let mut cur_secure = true;
    let mut cur_security = String::new();
    let mut cur_band = String::new();
    let mut has_block = false;

    let flush = |out: &mut Vec<Wifi>, ssid: &str, sig: u32, secure: bool, sec: &str, band: &str| {
        let ssid = ssid.trim();
        if ssid.is_empty() {
            return;
        }
        let known_profile = saved.iter().find(|p| p.eq_ignore_ascii_case(ssid)).cloned();
        let known = known_profile.is_some();
        let connected = !connected_ssid.is_empty() && ssid.eq_ignore_ascii_case(connected_ssid);
        let security = if !sec.is_empty() {
            sec.to_string()
        } else if secure {
            "WPA2".to_string()
        } else {
            "Open".to_string()
        };
        merge_wifi(
            out,
            Wifi {
                ssid: ssid.to_string(),
                signal: sig.min(100),
                secure,
                known,
                connected,
                profile: known_profile.unwrap_or_default(),
                band: band.to_string(),
                security,
            },
        );
    };

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let Some((lhs, rhs)) = line.split_once(':') else { continue };
        let key = lhs.trim();
        let val = rhs.trim();
        let key_upper = key.to_ascii_uppercase();

        // `SSID 1 : Deco - 5G` (not `BSSID 1 : ...`).
        if key_upper.starts_with("SSID ") && key[5..].trim().chars().all(|c| c.is_ascii_digit()) {
            if has_block {
                flush(&mut out, &cur_ssid, cur_signal, cur_secure, &cur_security, &cur_band);
            }
            cur_ssid = val.to_string();
            cur_signal = 0;
            cur_secure = true;
            cur_security.clear();
            cur_band.clear();
            has_block = true;
            continue;
        }
        if !has_block {
            continue;
        }
        let val_upper = val.to_ascii_uppercase();
        if val_upper.contains("WPA3") {
            cur_secure = true;
            cur_security = if val_upper.contains("ENTERPRISE") { "WPA3-Enterprise".into() } else { "WPA3".into() };
        } else if val_upper.contains("WPA2") {
            cur_secure = true;
            cur_security = if val_upper.contains("ENTERPRISE") { "WPA2-Enterprise".into() } else { "WPA2".into() };
        } else if val_upper.contains("WPA") {
            cur_secure = true;
            cur_security = "WPA".into();
        } else if val_upper == "OPEN" || val_upper == "ABIERTA" || val_upper == "OUVERT" || val_upper == "OFFEN" {
            cur_secure = false;
            cur_security = "Open".into();
        } else if val_upper.contains("WEP") {
            cur_secure = true;
            cur_security = "WEP".into();
        }

        if let Some(pct) = val.strip_suffix('%').and_then(|n| n.trim().parse::<u32>().ok()) {
            cur_signal = cur_signal.max(pct.min(100));
            continue;
        }

        if val_upper.contains("GHZ") {
            let b = if val.contains('6') && !val.contains("2.4") && !val.contains('5') {
                "6 GHz"
            } else if val.contains('5') {
                "5 GHz"
            } else if val.contains("2.4") || val.contains("2,4") {
                "2.4 GHz"
            } else {
                ""
            };
            if band_rank(b) > band_rank(&cur_band) {
                cur_band = b.to_string();
            }
            continue;
        }

        if cur_band.is_empty() && (key_upper == "CHANNEL" || key_upper == "CANAL" || key_upper == "KANAL") {
            if let Ok(ch) = val.parse::<u32>() {
                let b = band_from_channel(ch);
                if !b.is_empty() {
                    cur_band = b.to_string();
                }
            }
        }
    }
    if has_block {
        flush(&mut out, &cur_ssid, cur_signal, cur_secure, &cur_security, &cur_band);
    }
    out.sort_by_key(|w| (!w.connected, !w.known, std::cmp::Reverse(w.signal)));
    out
}

fn paired() -> Vec<Bluetooth> {
    const CONNECTED: &HSTRING = h!("System.Devices.Aep.IsConnected");
    const BATTERY: &HSTRING = h!("{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2");
    let ask = |selector: Result<HSTRING>| -> Result<Vec<Bluetooth>> {
        let props: windows_collections::IIterable<HSTRING> = vec![CONNECTED.clone()].into();
        let all = DeviceInformation::FindAllAsyncAqsFilterAndAdditionalProperties(&selector?, &props)?.join()?;
        Ok(all
            .into_iter()
            .filter_map(|d| {
                let on = d.Properties().ok()?.Lookup(CONNECTED).ok().and_then(|v| v.cast::<windows::Foundation::IReference<bool>>().ok()?.Value().ok()).unwrap_or(false);
                Some(Bluetooth { name: d.Name().ok()?.to_string(), connected: on, battery: None })
            })
            .collect())
    };
    let mut out = ask(BluetoothDevice::GetDeviceSelectorFromPairingState(true)).unwrap_or_default();
    for d in ask(BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)).unwrap_or_default() {
        match out.iter_mut().find(|o| o.name == d.name) {
            Some(o) => o.connected |= d.connected,
            None => out.push(d),
        }
    }
    // Battery levels hang on a driver-level device with a similar name.
    if out.iter().any(|d| d.connected) {
        let levels = || -> Result<Vec<(String, u8)>> {
            let props: windows_collections::IIterable<HSTRING> = vec![BATTERY.clone()].into();
            let all = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(h!("System.Devices.DeviceInstanceId:~<\"BTH\""), &props, DeviceInformationKind::Device)?.join()?;
            Ok(all
                .into_iter()
                .filter_map(|d| {
                    let v = d.Properties().ok()?.Lookup(BATTERY).ok()?.cast::<windows::Foundation::IReference<u8>>().ok()?.Value().ok()?;
                    Some((d.Name().ok()?.to_string(), v))
                })
                .collect())
        };
        for (name, v) in levels().unwrap_or_default() {
            if let Some(d) = out.iter_mut().find(|d| d.connected && name.starts_with(&d.name)) {
                d.battery = Some(v.min(100));
            }
        }
    }
    out.retain(|d| !d.name.is_empty());
    out.sort_by_key(|d| (!d.connected, d.name.to_lowercase()));
    out
}

pub fn start(post: Post<Net>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    let own = tx.clone();
    crate::util::thread("network", move || {
        let send = own.clone();
        let _ = NetworkInformation::NetworkStatusChanged(&NetworkStatusChangedEventHandler::new(move |_| {
            let _ = send.send(Cmd::Refresh);
            Ok(())
        }));
        for kind in [RadioKind::WiFi, RadioKind::Bluetooth] {
            if let Some(r) = radio(kind) {
                let send = own.clone();
                let _ = r.StateChanged(&windows::Foundation::TypedEventHandler::new(move |_, _| {
                    let _ = send.send(Cmd::Refresh);
                    Ok(())
                }));
                // Keep it: the event dies with the object.
                std::mem::forget(r);
            }
        }
        let mut net = Net::default();
        let mut pending: Option<Scan> = None;
        let mut last = None;
        let mut cmd = Cmd::Refresh;
        loop {
            let scan = matches!(cmd, Cmd::Scan);
            let devices = matches!(cmd, Cmd::Devices);
            match cmd {
                Cmd::Scanned(until) => {
                    // An answer can arrive just after its timeout, even during another scan.
                    if let Some(done) = pending.take_if(|s| s.notice.until == until) {
                        done.wlan.read(&mut net);
                    }
                }
                Cmd::WifiPower(on) => power(RadioKind::WiFi, on),
                Cmd::BluetoothPower(on) => power(RadioKind::Bluetooth, on),
                Cmd::Connect(ssid, pw) => {
                    net.failed = None;
                    match Wlan::open().and_then(|w| w.connect(&ssid, pw.as_deref())) {
                        Some(forget_on_fail) => later(&own, 1500, Cmd::Check(ssid, 10, forget_on_fail)),
                        None => net.failed = Some(ssid),
                    }
                    later(&own, 2500, Cmd::Scan);
                }
                Cmd::Check(ssid, left, forget_on_fail) => {
                    if let Some(w) = Wlan::open() {
                        let mut probe_net = net.clone();
                        w.read(&mut probe_net);
                        let on = probe_net.networks.iter().any(|n| n.ssid == ssid && n.connected)
                            || probe_net.details.as_ref().is_some_and(|d| d.ssid == ssid);
                        if on {
                            later(&own, 0, Cmd::Scan);
                        } else if left > 0 {
                            later(&own, 1500, Cmd::Check(ssid, left - 1, forget_on_fail));
                        } else {
                            // A wrong password must not stay, or nobody would be asked for the right one.
                            if forget_on_fail {
                                w.forget(&ssid);
                            }
                            net.failed = Some(ssid);
                            later(&own, 0, Cmd::Scan);
                        }
                    }
                }
                Cmd::Disconnect => unsafe {
                    if let Some(w) = Wlan::open() {
                        WlanDisconnect(w.handle, &w.interface, None);
                    }
                },
                _ => {}
            }
            if scan {
                // Immediately emit the cached network list + live connected details (<5ms) BEFORE
                // awaiting WinRT radios or active `WlanScan` so the Wi-Fi panel opens populated!
                // Still trigger `WlanScan` asynchronously so the Wi-Fi radio refreshes Windows's
                // BSS cache (which also feeds the `netsh` fallback on Win11 24H2!).
                if let Some(w) = Wlan::open() {
                    w.read(&mut net);
                    if !net.blocked && pending.is_none() {
                        pending = Scan::start(w, own.clone());
                    }
                    net.scanning = pending.is_some();
                    if last.as_ref() != Some(&net) {
                        last = Some(net.clone());
                        post(net.clone());
                    }
                }
            }
            status(&mut net);
            (net.wifi, net.bluetooth) = radios_state();
            if net.wifi != Some(true) {
                pending = None;
                net.details = None;
                if net.wifi == Some(false) {
                    net.networks.clear();
                }
            } else if net.wireless {
                if net.details.is_none() {
                    net.details = Wlan::open().and_then(|w| w.details()).or_else(|| fallback_wifi_details(&net));
                }
            } else {
                net.details = None;
            }
            net.scanning = pending.is_some();
            if devices {
                net.devices = if net.bluetooth == Some(true) { paired() } else { vec![] };
            }
            if last.as_ref() != Some(&net) {
                last = Some(net.clone());
                post(net.clone());
            }
            let Some(c) = Scan::next(&rx, pending.as_ref().map(|s| s.notice.until)) else { break };
            cmd = c;
        }
    });
    tx
}
fn later(tx: &Sender<Cmd>, ms: u64, c: Cmd) {
    let tx = tx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(ms));
        let _ = tx.send(c);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_netsh_networks_across_bands_and_saved_profiles() {
        let sample = "\
Interface name : Wi-Fi\n\
There are 3 networks currently visible.\n\
\n\
SSID 1 : Deco - 5G\n\
    Network type            : Infrastructure\n\
    Authentication          : WPA2-Personal\n\
    Encryption              : CCMP\n\
    BSSID 1                 : 60:a4:b7:10:5f:93\n\
         Signal             : 84%\n\
         Band               : 5 GHz\n\
         Channel            : 48\n\
\n\
SSID 2 : Deco-IoT\n\
    Network type            : Infrastructure\n\
    Authentication          : WPA3-Personal\n\
    Encryption              : GCMP\n\
    BSSID 1                 : 66:a4:b7:10:6e:a2\n\
         Signal             : 95%\n\
         Band               : 2.4 GHz\n\
         Channel            : 8\n\
    BSSID 2                 : 96:90:2d:d1:09:d7\n\
         Signal             : 82%\n\
         Band               : 5 GHz\n\
         Channel            : 48\n\
\n\
SSID 3 : Cafe Free\n\
    Network type            : Infrastructure\n\
    Authentication          : Open\n\
    Encryption              : None\n\
    BSSID 1                 : 11:22:33:44:55:66\n\
         Signal             : 41%\n\
         Channel            : 11\n";
        let saved = vec!["Deco - 5G".into(), "Deco-IoT".into()];
        let list = parse_netsh_networks(sample, "Deco - 5G", &saved);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].ssid, "Deco - 5G");
        assert!(list[0].connected && list[0].known && list[0].secure);
        assert_eq!(list[0].band, "5 GHz");
        assert_eq!(list[0].security, "WPA2");

        assert_eq!(list[1].ssid, "Deco-IoT");
        assert!(!list[1].connected && list[1].known && list[1].secure);
        assert_eq!(list[1].signal, 95);
        assert_eq!(list[1].band, "5 GHz");
        assert_eq!(list[1].security, "WPA3");

        assert_eq!(list[2].ssid, "Cafe Free");
        assert!(!list[2].secure && !list[2].known);
        assert_eq!(list[2].band, "2.4 GHz");
        assert_eq!(list[2].security, "Open");
    }

    #[test]
    fn wifi_band_channel_security_and_ipv4_helpers() {
        assert_eq!(band_from_freq_khz(2_437_000), "2.4 GHz");
        assert_eq!(channel_from_freq_khz(2_437_000), 6);
        assert_eq!(band_from_freq_khz(5_240_000), "5 GHz");
        assert_eq!(channel_from_freq_khz(5_240_000), 48);
        assert_eq!(band_from_freq_khz(6_175_000), "6 GHz");
        assert_eq!(channel_from_freq_khz(6_175_000), 45);
        assert_eq!(band_from_channel(11), "2.4 GHz");
        assert_eq!(band_from_channel(48), "5 GHz");
        assert_eq!(auth_label(false, DOT11_AUTH_ALGO_80211_OPEN), "Open");
        assert_eq!(auth_label(true, DOT11_AUTH_ALGO_WPA3_SAE), "WPA3");
        assert_eq!(auth_label(true, DOT11_AUTH_ALGO_RSNA_PSK), "WPA2");
        assert_eq!(auth_label(true, DOT11_AUTH_ALGO_WPA_PSK), "WPA");
        assert_eq!(format_ipv4(u32::from_ne_bytes([192, 168, 1, 42])), "192.168.1.42");
        assert_eq!(wifi_gen_from_phy(DOT11_PHY_TYPE(10)), "Wi-Fi 7 (802.11be)");
        assert_eq!(wifi_gen_from_phy(DOT11_PHY_TYPE(9)), "Wi-Fi 6 (802.11ax)");
        assert_eq!(wifi_gen_from_phy(DOT11_PHY_TYPE(8)), "Wi-Fi 5 (802.11ac)");
        assert_eq!(wifi_gen_from_phy(DOT11_PHY_TYPE(7)), "Wi-Fi 4 (802.11n)");
        assert_eq!(wifi_gen_from_radio("802.11be"), "Wi-Fi 7 (802.11be)");
        assert_eq!(wifi_gen_from_radio("802.11ax"), "Wi-Fi 6 (802.11ax)");
        assert_eq!(wifi_gen_from_radio("802.11ac"), "Wi-Fi 5 (802.11ac)");
        assert_eq!(wifi_gen_from_radio("802.11n"), "Wi-Fi 4 (802.11n)");
    }

    #[test]
    fn read_again_only_when_our_adapter_finishes_scanning() {
        let (tx, rx) = channel();
        let n = Notice { interface: GUID::from_u128(1), until: Instant::now(), tx };
        let notify = |interface, code: WLAN_NOTIFICATION_ACM| {
            let mut data = L2_NOTIFICATION_DATA { NotificationSource: WLAN_NOTIFICATION_SOURCE_ACM, NotificationCode: code.0 as u32, InterfaceGuid: interface, ..Default::default() };
            unsafe { scanned(&mut data, std::ptr::from_ref(&n).cast_mut().cast()) };
        };
        notify(GUID::from_u128(2), wlan_notification_acm_scan_complete);
        notify(n.interface, wlan_notification_acm_connection_complete);
        assert!(rx.try_recv().is_err());
        for code in [wlan_notification_acm_scan_complete, wlan_notification_acm_scan_fail] {
            notify(n.interface, code);
            assert!(matches!(rx.try_recv(), Ok(Cmd::Scanned(t)) if t == n.until));
        }
    }

    #[test]
    fn a_missing_notification_leaves_other_requests_free_and_still_updates_the_list() {
        let (tx, rx) = channel();
        tx.send(Cmd::Disconnect).unwrap();
        assert!(matches!(Scan::next(&rx, Some(Instant::now() + Duration::from_secs(4))), Some(Cmd::Disconnect)));
        let until = Instant::now();
        assert!(matches!(Scan::next(&rx, Some(until)), Some(Cmd::Scanned(t)) if t == until));
    }
    #[test]
    fn open_profile() {
        let p = profile_for("open", "", DOT11_AUTH_ALGO_80211_OPEN, DOT11_CIPHER_ALGO_NONE).unwrap();
        assert!(
            p.contains("<authentication>open</authentication>") && p.contains("<encryption>none</encryption>") && p.contains("<connectionMode>manual</connectionMode>") && !p.contains("sharedKey")
        );
    }
    #[test]
    fn wpa2_and_wpa_profiles() {
        let wpa2_aes = profile_for("home", "secret", DOT11_AUTH_ALGO_RSNA_PSK, DOT11_CIPHER_ALGO_CCMP).unwrap();
        assert!(
            wpa2_aes.contains("<authentication>WPA2PSK</authentication>")
                && wpa2_aes.contains("<encryption>AES</encryption>")
                && wpa2_aes.contains("<connectionMode>auto</connectionMode>")
                && wpa2_aes.contains("<keyMaterial>secret</keyMaterial>")
        );
        let wpa2_tkip = profile_for("home", "secret", DOT11_AUTH_ALGO_RSNA_PSK, DOT11_CIPHER_ALGO_TKIP).unwrap();
        assert!(wpa2_tkip.contains("<authentication>WPA2PSK</authentication>") && wpa2_tkip.contains("<encryption>TKIP</encryption>"));
        let wpa_aes = profile_for("old", "secret", DOT11_AUTH_ALGO_WPA_PSK, DOT11_CIPHER_ALGO_CCMP).unwrap();
        assert!(wpa_aes.contains("<authentication>WPAPSK</authentication>") && wpa_aes.contains("<encryption>AES</encryption>"));
        let wpa_tkip = profile_for("old", "secret", DOT11_AUTH_ALGO_WPA_PSK, DOT11_CIPHER_ALGO_TKIP).unwrap();
        assert!(wpa_tkip.contains("<authentication>WPAPSK</authentication>") && wpa_tkip.contains("<encryption>TKIP</encryption>"));
    }
    #[test]
    fn wpa3_sae_profile() {
        let p = profile_for("modern", "secret", DOT11_AUTH_ALGO_WPA3_SAE, DOT11_CIPHER_ALGO_CCMP).unwrap();
        assert!(
            p.contains("<authentication>WPA3SAE</authentication>") && p.contains("<encryption>AES</encryption>") && p.contains("<connectionMode>auto</connectionMode>") && p.contains("<sharedKey>")
        );
    }
    #[test]
    fn names_cannot_break_the_profile() {
        let p = profile_for("a<b>&\"c", "p&<w\">", DOT11_AUTH_ALGO_RSNA_PSK, DOT11_CIPHER_ALGO_CCMP).unwrap();
        assert!(p.contains("<name>a&lt;b&gt;&amp;&quot;c</name>") && p.contains("<keyMaterial>p&amp;&lt;w&quot;&gt;</keyMaterial>"));
    }
    #[test]
    fn enterprise_and_empty_password_rejected() {
        for auth in [DOT11_AUTH_ALGO_RSNA, DOT11_AUTH_ALGO_WPA, DOT11_AUTH_ALGO_WPA3, DOT11_AUTH_ALGO_WPA3_ENT, DOT11_AUTH_ALGO_WPA3_ENT_192] {
            assert!(profile_for("corp", "secret", auth, DOT11_CIPHER_ALGO_CCMP).is_none());
        }
        for auth in [DOT11_AUTH_ALGO_RSNA_PSK, DOT11_AUTH_ALGO_WPA_PSK, DOT11_AUTH_ALGO_WPA3_SAE] {
            assert!(profile_for("home", "", auth, DOT11_CIPHER_ALGO_CCMP).is_none());
        }
    }
}
