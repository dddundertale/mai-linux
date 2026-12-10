//! Linux USB, hidraw, serial, and conflicting-process probing for ADX3.

use crate::protocol::{find_model, DeviceMode, DeviceModel, DFU_VID_PID};
use serde::Serialize;
use serialport::{available_ports, SerialPortType};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const CONFLICT_MARKERS: [&str; 5] = [
    "sinmai.exe",
    "amdaemon.exe",
    "adx3-keepalive.py",
    "noron-usb-bridge.py",
    "noron.exe",
];

#[derive(Debug, Clone, Serialize)]
pub struct ProbedDevice {
    pub vid: u16,
    pub pid: u16,
    pub bus: u8,
    pub address: u8,
    pub label: String,
    pub mode: Option<DeviceMode>,
    pub usb_interface: Option<u8>,
    pub is_dfu: bool,
    pub serial_number: String,
    pub manufacturer: String,
    pub product: String,
    pub guess: String,
    pub hidraw_paths: Vec<String>,
    pub serial_ports: Vec<String>,
    #[serde(skip_serializing)]
    pub model: Option<&'static DeviceModel>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SerialNodes {
    pub touch_port: Option<String>,
    pub touch_target: Option<String>,
    pub led_port: Option<String>,
    pub led_target: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConflictProcess {
    pub pid: u32,
    pub marker: String,
    pub cmdline: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProbeReport {
    pub devices: Vec<ProbedDevice>,
    pub serial: SerialNodes,
    pub conflicts: Vec<ConflictProcess>,
}

fn find_hidraw_paths(vid: u16, pid: u16, usb_iface: Option<u8>) -> Vec<String> {
    let expected_id = format!(":{vid:08X}:{pid:08X}");
    let iface_suffix = usb_iface.map(|i| format!(".{i}"));
    let mut paths = Vec::new();

    let Ok(entries) = fs::read_dir("/sys/class/hidraw") else {
        return paths;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();

    for name in names {
        let dev_link = Path::new("/sys/class/hidraw").join(&name).join("device");
        let Ok(dev_real) = fs::canonicalize(&dev_link) else {
            continue;
        };
        let Ok(uevent) = fs::read_to_string(dev_link.join("uevent")) else {
            continue;
        };
        if !uevent.to_ascii_uppercase().contains(&expected_id) {
            continue;
        }
        if let Some(ref suffix) = iface_suffix {
            let matches_iface = dev_real.components().any(|c| {
                let s = c.as_os_str().to_string_lossy();
                s.contains(':') && s.ends_with(suffix.as_str())
            });
            if !matches_iface {
                continue;
            }
        }
        paths.push(format!("/dev/{name}"));
    }
    paths
}

fn guess_device_brand(
    model: Option<&DeviceModel>,
    serial_ports_count: usize,
    manufacturer: &str,
    product: &str,
) -> String {
    let Some(m) = model else {
        return product.to_string();
    };
    let prefix = if serial_ports_count == 0 && m.mode == DeviceMode::Io4 {
        "[Official IO4] "
    } else if serial_ports_count == 1
        && (product.contains("Composite") || manufacturer.contains("MusicGame"))
    {
        "[ADX] "
    } else if serial_ports_count == 4 && m.mode == DeviceMode::Io4 {
        "[OniiMai] "
    } else {
        ""
    };
    format!("{prefix}{product}")
}

fn discover_vendor_hid_interface(dev: &rusb::Device<rusb::GlobalContext>) -> Option<u8> {
    let cfg = dev.active_config_descriptor().ok()?;
    let mut fallback: Option<u8> = None;
    for iface in cfg.interfaces() {
        for desc in iface.descriptors() {
            // Class 3 = HID; skip Boot Keyboard (subclass=1, protocol=1 or protocol=1).
            if desc.class_code() != 3 || desc.protocol_code() == 1 {
                continue;
            }
            let has_int_in = desc.endpoint_descriptors().any(|ep| {
                ep.direction() == rusb::Direction::In
                    && ep.transfer_type() == rusb::TransferType::Interrupt
            });
            if !has_int_in {
                continue;
            }
            if desc.sub_class_code() == 0 && desc.protocol_code() == 0 {
                return Some(iface.number());
            }
            if fallback.is_none() {
                fallback = Some(iface.number());
            }
        }
    }
    fallback
}

pub fn probe_devices() -> Vec<ProbedDevice> {
    let mut found = Vec::new();
    let ports = available_ports().unwrap_or_default();
    let Ok(usb_list) = rusb::devices() else {
        return found;
    };

    for dev in usb_list.iter() {
        let Ok(desc) = dev.device_descriptor() else {
            continue;
        };
        let vid = desc.vendor_id();
        let pid = desc.product_id();
        let model = find_model(vid, pid);
        let is_dfu = (vid, pid) == DFU_VID_PID;
        if model.is_none() && !is_dfu {
            continue;
        }

        let (manufacturer, product, serial_number) = match dev.open() {
            Ok(handle) => {
                let timeout = Duration::from_millis(200);
                let lang = handle
                    .read_languages(timeout)
                    .ok()
                    .and_then(|l| l.into_iter().next());
                if let Some(lang) = lang {
                    (
                        handle
                            .read_manufacturer_string(lang, &desc, timeout)
                            .unwrap_or_default(),
                        handle
                            .read_product_string(lang, &desc, timeout)
                            .unwrap_or_default(),
                        handle
                            .read_serial_number_string(lang, &desc, timeout)
                            .unwrap_or_default(),
                    )
                } else {
                    (String::new(), String::new(), String::new())
                }
            }
            Err(_) => (String::new(), String::new(), String::new()),
        };

        let matched_ports: Vec<String> = ports
            .iter()
            .filter_map(|p| match &p.port_type {
                SerialPortType::UsbPort(info) => {
                    let sn_match = !serial_number.is_empty()
                        && info.serial_number.as_deref() == Some(serial_number.as_str());
                    let vid_pid_match = info.vid == vid && info.pid == pid;
                    if sn_match || vid_pid_match {
                        Some(p.port_name.clone())
                    } else {
                        None
                    }
                }
                _ => None,
            })
            .collect();

        let usb_interface = model.and_then(|m| m.usb_interface).or_else(|| {
            if model.is_some() {
                discover_vendor_hid_interface(&dev)
            } else {
                None
            }
        });
        let hidraw_paths = find_hidraw_paths(vid, pid, usb_interface);
        let label = model
            .map(|m| m.label.to_string())
            .unwrap_or_else(|| "DFU Bootloader".to_string());
        let guess = guess_device_brand(model, matched_ports.len(), &manufacturer, &product);

        found.push(ProbedDevice {
            vid,
            pid,
            bus: dev.bus_number(),
            address: dev.address(),
            label,
            mode: model.map(|m| m.mode),
            usb_interface,
            is_dfu,
            serial_number,
            manufacturer,
            product,
            guess,
            hidraw_paths,
            serial_ports: matched_ports,
            model,
        });
    }
    found
}

fn resolve_symlink(path: &str) -> (Option<String>, Option<String>) {
    let p = PathBuf::from(path);
    if !p.exists() {
        return (None, None);
    }
    let target = fs::canonicalize(&p)
        .ok()
        .map(|t| t.to_string_lossy().into_owned());
    (Some(path.to_string()), target)
}

pub fn find_serial_nodes() -> SerialNodes {
    let (touch_port, touch_target) = resolve_symlink("/dev/mai_touch");
    let (led_port, led_target) = resolve_symlink("/dev/mai_led");
    SerialNodes {
        touch_port,
        touch_target,
        led_port,
        led_target,
    }
}

pub fn find_conflicting_processes() -> Vec<ConflictProcess> {
    let mut conflicts = Vec::new();
    let my_pid = std::process::id();
    let Ok(entries) = fs::read_dir("/proc") else {
        return conflicts;
    };

    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(pid) = name.parse::<u32>() else {
            continue;
        };
        if pid == my_pid {
            continue;
        }
        let Ok(raw) = fs::read(entry.path().join("cmdline")) else {
            continue;
        };
        if raw.is_empty() {
            continue;
        }
        let cmdline = String::from_utf8_lossy(&raw)
            .replace('\0', " ")
            .trim()
            .to_string();
        let lower = cmdline.to_ascii_lowercase();
        for &marker in &CONFLICT_MARKERS {
            if lower.contains(marker) {
                conflicts.push(ConflictProcess {
                    pid,
                    marker: marker.to_string(),
                    cmdline,
                });
                break;
            }
        }
    }
    conflicts
}

pub fn probe_all() -> ProbeReport {
    ProbeReport {
        devices: probe_devices(),
        serial: find_serial_nodes(),
        conflicts: find_conflicting_processes(),
    }
}
