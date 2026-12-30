//! Native Windows Bluetooth battery level reader & low-battery alert tracker.
//!
//! Reads Windows PnP Bluetooth battery properties directly via `cfgmgr32.dll`
//! (`CM_Get_Device_ID_List_SizeW` / `CM_Get_Device_ID_ListW` / `CM_Get_DevNode_PropertyW` with
//! `DEVPKEY_Bluetooth_Battery` `{104EA319-6EE2-4701-BD47-8DDBF425BBE5}, 2` and
//! `DEVPKEY_Device_IsConnected`) — zero extra crates, zero heavy polling, and 0 idle RAM.
use std::collections::{HashMap, HashSet};
use windows::core::GUID;
use windows::Win32::Foundation::PROPERTYKEY;

const CR_SUCCESS: u32 = 0;
const CM_GETIDLIST_FILTER_PRESENT: u32 = 0x0000_0100;
const DEVPROP_TYPE_BYTE: u32 = 0x0000_0003;
const DEVPROP_TYPE_BOOLEAN: u32 = 0x0000_0011;
const DEVPROP_TYPE_STRING: u32 = 0x0000_0012;

/// `DEVPKEY_Bluetooth_Battery`: `{104EA319-6EE2-4701-BD47-8DDBF425BBE5}, 2` (BYTE 0..=100).
const DEVPKEY_BLUETOOTH_BATTERY: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x104E_A319_6EE2_4701_BD47_8DDB_F425_BBE5),
    pid: 2,
};

/// `DEVPKEY_Device_FriendlyName`: `{A45C254E-DF1C-4EFD-8020-67D146A850E0}, 14`.
const DEVPKEY_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xA45C_254E_DF1C_4EFD_8020_67D1_46A8_50E0),
    pid: 14,
};

/// `DEVPKEY_Device_DeviceDesc`: `{A45C254E-DF1C-4EFD-8020-67D146A850E0}, 2`.
const DEVPKEY_DEVICE_DESC: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xA45C_254E_DF1C_4EFD_8020_67D1_46A8_50E0),
    pid: 2,
};

/// `DEVPKEY_Device_IsConnected` (`DEVPKEY_Aep_IsConnected` / PnP connected state):
/// `{83DA6326-97A6-4088-9453-A1923F573B29}, 15` (DEVPROP_TYPE_BOOLEAN).
const DEVPKEY_DEVICE_IS_CONNECTED: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x83DA_6326_97A6_4088_9453_A192_3F57_3B29),
    pid: 15,
};

#[link(name = "cfgmgr32")]
extern "system" {
    fn CM_Get_Device_ID_List_SizeW(pul_len: *mut u32, psz_filter: *const u16, ul_flags: u32) -> u32;
    fn CM_Get_Device_ID_ListW(psz_filter: *const u16, buffer: *mut u16, buffer_len: u32, ul_flags: u32) -> u32;
    fn CM_Locate_DevNodeW(pdn_dev_inst: *mut u32, p_device_id: *const u16, ul_flags: u32) -> u32;
    fn CM_Get_DevNode_PropertyW(
        dn_dev_inst: u32,
        property_key: *const PROPERTYKEY,
        property_type: *mut u32,
        property_buffer: *mut u8,
        property_buffer_size: *mut u32,
        ul_flags: u32,
    ) -> u32;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BtDeviceKind {
    Headphones,
    Gamepad,
    Mouse,
    Keyboard,
    Device,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BtBatteryInfo {
    pub id: String,
    pub name: String,
    pub kind: BtDeviceKind,
    pub pct: u8,
    pub connected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BtBatteryEvent {
    Connected(BtBatteryInfo),
    LowBattery(BtBatteryInfo),
}

/// Classify a Bluetooth peripheral cleanly from its friendly name.
pub fn classify_bt_kind(name: &str) -> BtDeviceKind {
    let low = name.to_ascii_lowercase();
    if [
        "airpods", "buds", "headphone", "headset", "earbud", "wh-1000", "wf-1000", "bose",
        "beats", "jabra", "hyperx", "arctis", "cloud", "audio", "hands-free", "sennheiser",
        "sony", "qc", "soundcore",
    ]
    .iter()
    .any(|k| low.contains(k))
    {
        return BtDeviceKind::Headphones;
    }
    if ["xbox", "dualsense", "dualshock", "controller", "gamepad", "joy-con", "pro controller", "8bitdo", "scuf"]
        .iter()
        .any(|k| low.contains(k))
    {
        return BtDeviceKind::Gamepad;
    }
    if ["mouse", "mx master", "mx anywhere", "deathadder", "viper", "superlight", "g pro", "trackball", "trackpad"]
        .iter()
        .any(|k| low.contains(k))
    {
        return BtDeviceKind::Mouse;
    }
    if ["keyboard", "keychron", "mx keys", "nuphy", "wooting", "hhkb", "anne pro"]
        .iter()
        .any(|k| low.contains(k))
    {
        return BtDeviceKind::Keyboard;
    }
    BtDeviceKind::Device
}

fn read_devnode_string(devnode: u32, key: &PROPERTYKEY) -> Option<String> {
    let mut prop_type = 0u32;
    let mut size = 0u32;
    unsafe {
        CM_Get_DevNode_PropertyW(devnode, key, &mut prop_type, std::ptr::null_mut(), &mut size, 0);
        if !(2..=4096).contains(&size) || prop_type != DEVPROP_TYPE_STRING {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        if CM_Get_DevNode_PropertyW(devnode, key, &mut prop_type, buf.as_mut_ptr(), &mut size, 0) != CR_SUCCESS {
            return None;
        }
        let u16s: Vec<u16> = buf
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .take_while(|&c| c != 0)
            .collect();
        let s = String::from_utf16_lossy(&u16s).trim().to_string();
        (!s.is_empty()).then_some(s)
    }
}

fn read_devnode_u8(devnode: u32, key: &PROPERTYKEY) -> Option<u8> {
    let mut prop_type = 0u32;
    let mut val = 0u8;
    let mut size = 1u32;
    unsafe {
        if CM_Get_DevNode_PropertyW(devnode, key, &mut prop_type, &mut val, &mut size, 0) == CR_SUCCESS
            && prop_type == DEVPROP_TYPE_BYTE
        {
            Some(val)
        } else {
            None
        }
    }
}

fn read_devnode_bool(devnode: u32, key: &PROPERTYKEY) -> Option<bool> {
    let mut prop_type = 0u32;
    let mut val = 0u8;
    let mut size = 1u32;
    unsafe {
        if CM_Get_DevNode_PropertyW(devnode, key, &mut prop_type, &mut val, &mut size, 0) == CR_SUCCESS
            && prop_type == DEVPROP_TYPE_BOOLEAN
        {
            Some(val != 0)
        } else {
            None
        }
    }
}

/// Clean redundant Windows Bluetooth profile suffixes (`" Hands-Free AG"`, `" Avrcp Transport"`).
fn clean_bt_name(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for suffix in [" Hands-Free AG Audio", " Hands-Free", " Stereo", " Avrcp Transport", " LE"] {
        if s.len() > suffix.len() && s.ends_with(suffix) {
            s.truncate(s.len() - suffix.len());
            s = s.trim().to_string();
        }
    }
    s
}

/// Snapshot all currently present Windows Bluetooth devices that report a valid battery percentage.
pub fn scan_bt_batteries() -> Vec<BtBatteryInfo> {
    let mut len = 0u32;
    let mut out_map: HashMap<String, BtBatteryInfo> = HashMap::new();
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut len, std::ptr::null(), CM_GETIDLIST_FILTER_PRESENT) != CR_SUCCESS || len < 2 {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        if CM_Get_Device_ID_ListW(std::ptr::null(), buf.as_mut_ptr(), len, CM_GETIDLIST_FILTER_PRESENT) != CR_SUCCESS {
            return Vec::new();
        }
        let mut start = 0usize;
        while start < buf.len() {
            let Some(rel_end) = buf[start..].iter().position(|&c| c == 0) else { break };
            if rel_end == 0 {
                break;
            }
            let slice = &buf[start..start + rel_end];
            start += rel_end + 1;
            let id_str = String::from_utf16_lossy(slice);
            let upper = id_str.to_ascii_uppercase();
            if !(upper.starts_with("BTHENUM\\") || upper.starts_with("BTHLE\\") || upper.starts_with("BTHLEDEVICE\\")) {
                continue;
            }
            let wide: Vec<u16> = slice.iter().copied().chain([0]).collect();
            let mut devnode = 0u32;
            if CM_Locate_DevNodeW(&mut devnode, wide.as_ptr(), 0) != CR_SUCCESS {
                continue;
            }
            let Some(pct) = read_devnode_u8(devnode, &DEVPKEY_BLUETOOTH_BATTERY) else { continue };
            if pct > 100 {
                continue;
            }
            let connected = read_devnode_bool(devnode, &DEVPKEY_DEVICE_IS_CONNECTED).unwrap_or(true);
            let raw_name = read_devnode_string(devnode, &DEVPKEY_FRIENDLY_NAME)
                .or_else(|| read_devnode_string(devnode, &DEVPKEY_DEVICE_DESC))
                .unwrap_or_else(|| "Bluetooth Device".into());
            let name = clean_bt_name(&raw_name);
            let key = name.to_ascii_lowercase();
            let kind = classify_bt_kind(&name);
            out_map
                .entry(key)
                .and_modify(|e| {
                    if connected && !e.connected {
                        e.connected = true;
                        e.pct = pct;
                    } else if pct < e.pct {
                        e.pct = pct;
                    }
                })
                .or_insert(BtBatteryInfo { id: id_str, name, kind, pct, connected });
        }
    }
    let mut out: Vec<BtBatteryInfo> = out_map.into_values().filter(|d| d.connected).collect();
    out.sort_by_key(|a| a.name.to_ascii_lowercase());
    out
}

/// Stateful Bluetooth battery tracker that emits `Connected` on newly connected devices and
/// `LowBattery` once when a device drops to `<= 15%` (re-arming cleanly once charged above `20%`).
#[derive(Default)]
pub struct BtBatteryTracker {
    devices: Vec<BtBatteryInfo>,
    seen_connected: HashSet<String>,
    warned_low: HashSet<String>,
    seeded: bool,
}

impl BtBatteryTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Last polled snapshot of connected Bluetooth devices with battery levels.
    pub fn devices(&self) -> &[BtBatteryInfo] {
        &self.devices
    }

    /// Poll Windows PnP Bluetooth devices and return newly emitted events.
    pub fn poll(&mut self) -> Vec<BtBatteryEvent> {
        let fresh = scan_bt_batteries();
        self.apply_snapshot(fresh)
    }

    /// Pure state transition (directly unit-tested without real Bluetooth hardware).
    pub fn apply_snapshot(&mut self, fresh: Vec<BtBatteryInfo>) -> Vec<BtBatteryEvent> {
        let mut events = Vec::new();
        let mut current_keys = HashSet::with_capacity(fresh.len());

        for dev in &fresh {
            if !dev.connected {
                continue;
            }
            let key = dev.name.to_ascii_lowercase();
            current_keys.insert(key.clone());

            let newly_connected = self.seen_connected.insert(key.clone());
            if self.seeded && newly_connected {
                events.push(BtBatteryEvent::Connected(dev.clone()));
            }
            if dev.pct <= 15 {
                if self.warned_low.insert(key) {
                    events.push(BtBatteryEvent::LowBattery(dev.clone()));
                }
            } else if dev.pct >= 20 {
                self.warned_low.remove(&key);
            }
        }

        // Remove disconnected devices from active set so reconnecting fires `Connected` again.
        self.seen_connected.retain(|k| current_keys.contains(k));
        self.devices = fresh;
        self.seeded = true;
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_dedups_connections_and_low_battery_hysteresis() {
        let dev = |name: &str, pct: u8| BtBatteryInfo {
            id: format!("BTHENUM\\{name}"),
            name: name.into(),
            kind: classify_bt_kind(name),
            pct,
            connected: true,
        };
        assert_eq!(classify_bt_kind("AirPods Pro"), BtDeviceKind::Headphones);
        assert_eq!(classify_bt_kind("Xbox Wireless Controller"), BtDeviceKind::Gamepad);
        assert_eq!(classify_bt_kind("MX Master 3S"), BtDeviceKind::Mouse);
        assert_eq!(classify_bt_kind("Keychron K2"), BtDeviceKind::Keyboard);

        let mut tr = BtBatteryTracker::new();
        // Initial seed does NOT spam Connected for already-connected devices.
        let ev0 = tr.apply_snapshot(vec![dev("MX Master 3S", 80)]);
        assert!(ev0.is_empty());

        // New device connects -> emits Connected once.
        let ev1 = tr.apply_snapshot(vec![dev("MX Master 3S", 80), dev("AirPods Pro", 60)]);
        assert_eq!(ev1.len(), 1);
        assert!(matches!(&ev1[0], BtBatteryEvent::Connected(d) if d.name == "AirPods Pro"));

        // Steady poll -> 0 events.
        assert!(tr.apply_snapshot(vec![dev("MX Master 3S", 78), dev("AirPods Pro", 58)]).is_empty());

        // Drop to 14% -> emits LowBattery once, does NOT repeat at 12%.
        let ev2 = tr.apply_snapshot(vec![dev("MX Master 3S", 78), dev("AirPods Pro", 14)]);
        assert_eq!(ev2.len(), 1);
        assert!(matches!(&ev2[0], BtBatteryEvent::LowBattery(d) if d.name == "AirPods Pro" && d.pct == 14));
        assert!(tr.apply_snapshot(vec![dev("MX Master 3S", 78), dev("AirPods Pro", 12)]).is_empty());

        // Charged above 20% -> re-arms low-battery alert cleanly.
        assert!(tr.apply_snapshot(vec![dev("MX Master 3S", 78), dev("AirPods Pro", 45)]).is_empty());
        let ev3 = tr.apply_snapshot(vec![dev("MX Master 3S", 78), dev("AirPods Pro", 15)]);
        assert_eq!(ev3.len(), 1);
        assert!(matches!(&ev3[0], BtBatteryEvent::LowBattery(_)));
    }
}
