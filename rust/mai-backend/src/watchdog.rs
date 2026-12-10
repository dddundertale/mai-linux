//! Watchdog-safe ADX3 session management and idle hidraw keepalive.

use noron_native::hid::{Adx3UsbTransport, FullDeviceStatus, NoronClient};
use noron_native::probe::{find_serial_nodes, probe_devices, ProbedDevice};
use noron_native::protocol::{DeviceMode, KeyState, LightConfig, Player, TouchDelay};
use noron_native::serial::{LedSerialClient, TouchSerialClient};
use serde::Serialize;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const O_NONBLOCK_FLAG: i32 = 0o4000;

#[derive(Debug, Clone, Serialize)]
pub struct NoronStatusPayload {
    pub device: ProbedDevice,
    pub status: FullDeviceStatus,
    pub touch_connected: bool,
    pub led_connected: bool,
}

pub type EventCallback = Arc<dyn Fn(&str, serde_json::Value) + Send + Sync>;

/// Background hidraw reader that prevents the 3.5s ADX3 USB watchdog reset while idle.
/// Automatically yields whenever a `KeepaliveHold` guard is active (Noron connected or game running).
pub struct KeepaliveManager {
    holds: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

pub struct KeepaliveHold {
    holds: Arc<AtomicUsize>,
}

impl Drop for KeepaliveHold {
    fn drop(&mut self) {
        self.holds.fetch_sub(1, Ordering::SeqCst);
    }
}

fn find_keepalive_hidraw() -> Option<String> {
    let entries = fs::read_dir("/sys/class/hidraw").ok()?;
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    for name in names {
        let uevent_path = format!("/sys/class/hidraw/{name}/device/uevent");
        let Ok(ue) = fs::read_to_string(uevent_path) else {
            continue;
        };
        let is_io4 = ue.contains("00000CA3:00000021") && ue.contains("input4");
        let is_hid = ue.contains("00002E3C:00005750") && ue.contains("input3");
        if is_io4 || is_hid {
            return Some(format!("/dev/{name}"));
        }
    }
    None
}

impl KeepaliveManager {
    pub fn start() -> Self {
        let holds = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let holds_c = Arc::clone(&holds);
        let stop_c = Arc::clone(&stop);

        let worker = thread::spawn(move || {
            let mut file: Option<File> = None;
            let mut buf = [0u8; 64];
            while !stop_c.load(Ordering::SeqCst) {
                if holds_c.load(Ordering::SeqCst) > 0 {
                    file = None;
                    thread::sleep(Duration::from_millis(40));
                    continue;
                }

                if file.is_none() {
                    if let Some(path) = find_keepalive_hidraw() {
                        if let Ok(f) = OpenOptions::new()
                            .read(true)
                            .custom_flags(O_NONBLOCK_FLAG)
                            .open(path)
                        {
                            file = Some(f);
                        }
                    }
                    if file.is_none() {
                        thread::sleep(Duration::from_millis(150));
                        continue;
                    }
                }

                if let Some(ref mut f) = file {
                    match f.read(&mut buf) {
                        Ok(0) => {
                            file = None;
                            thread::sleep(Duration::from_millis(100));
                        }
                        Ok(_) => {
                            thread::sleep(Duration::from_millis(1));
                        }
                        Err(e) if e.kind() == ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(8));
                        }
                        Err(_) => {
                            file = None;
                            thread::sleep(Duration::from_millis(150));
                        }
                    }
                }
            }
        });

        Self {
            holds,
            stop,
            worker: Some(worker),
        }
    }

    pub fn acquire_hold(&self) -> KeepaliveHold {
        self.holds.fetch_add(1, Ordering::SeqCst);
        // Give the idle reader a moment to close its fd before claiming USB or launching game.
        thread::sleep(Duration::from_millis(50));
        KeepaliveHold {
            holds: Arc::clone(&self.holds),
        }
    }
}

impl Drop for KeepaliveManager {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

struct ActiveConnection {
    client: Arc<Mutex<NoronClient>>,
    stop: Arc<AtomicBool>,
    _hold: KeepaliveHold,
    ep83_thread: Option<JoinHandle<()>>,
    touch_thread: Option<JoinHandle<()>>,
    device: ProbedDevice,
}

/// Manages an active Noron USB+Serial session with a continuous EP 0x83 watchdog thread.
pub struct NoronSession {
    active: Mutex<Option<ActiveConnection>>,
}

impl Default for NoronSession {
    fn default() -> Self {
        Self::new()
    }
}

impl NoronSession {
    pub fn new() -> Self {
        Self {
            active: Mutex::new(None),
        }
    }

    pub fn is_connected(&self) -> bool {
        self.active.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    pub fn disconnect(&self) {
        let conn = {
            let Ok(mut guard) = self.active.lock() else {
                return;
            };
            guard.take()
        };
        if let Some(mut c) = conn {
            c.stop.store(true, Ordering::SeqCst);
            if let Some(t) = c.ep83_thread.take() {
                let _ = t.join();
            }
            if let Some(t) = c.touch_thread.take() {
                let _ = t.join();
            }
        }
    }

    pub fn connect(
        &self,
        keepalive: &KeepaliveManager,
        emit: EventCallback,
        target_serial: Option<&str>,
    ) -> Result<NoronStatusPayload, String> {
        self.disconnect();
        let hold = keepalive.acquire_hold();

        let devices = probe_devices();
        let probed = devices
            .into_iter()
            .find(|d| {
                d.usb_interface.is_some()
                    && target_serial
                        .map(|sn| d.serial_number == sn)
                        .unwrap_or(true)
            })
            .ok_or_else(|| "未检测到可用的 ADX3 手台设备（IO4 / HID / Keyboard）".to_string())?;

        let transport = Adx3UsbTransport::open(&probed).map_err(|e| e.to_string())?;
        let mut client = NoronClient::new(transport);
        let status = client.read_status().map_err(|e| e.to_string())?;

        let serial_nodes = find_serial_nodes();
        let touch_connected = serial_nodes.touch_port.is_some();
        let led_connected = serial_nodes.led_port.is_some();

        let client_arc = Arc::new(Mutex::new(client));
        let stop = Arc::new(AtomicBool::new(false));

        let client_ep = Arc::clone(&client_arc);
        let stop_ep = Arc::clone(&stop);
        let emit_ep = Arc::clone(&emit);
        let ep83_thread = thread::spawn(move || {
            let mut last_keys: Option<Vec<&'static str>> = None;
            while !stop_ep.load(Ordering::SeqCst) {
                let res = {
                    let Ok(guard) = client_ep.lock() else {
                        break;
                    };
                    guard.read_keys(Duration::from_millis(5))
                };
                match res {
                    Ok(Some(ks)) => {
                        let pressed = ks.pressed_names();
                        if last_keys.as_ref() != Some(&pressed) {
                            emit_ep("noron_keys", serde_json::json!({ "keys": pressed }));
                            last_keys = Some(pressed);
                        }
                    }
                    Ok(None) => {}
                    Err(err) => {
                        emit_ep(
                            "noron_error",
                            serde_json::json!({ "message": err.to_string() }),
                        );
                        break;
                    }
                }
                thread::sleep(Duration::from_millis(1));
            }
        });

        let touch_port_candidate = serial_nodes
            .touch_port
            .clone()
            .or_else(|| probed.serial_ports.first().cloned());

        let touch_thread = touch_port_candidate.map(|port| {
            let stop_t = Arc::clone(&stop);
            let emit_t = Arc::clone(&emit);
            thread::spawn(move || {
                let mut tc: Option<TouchSerialClient> = None;
                let mut last_zones: Option<Vec<&'static str>> = None;

                while !stop_t.load(Ordering::SeqCst) {
                    if tc.is_none() {
                        let candidate = if std::path::Path::new("/dev/mai_touch").exists() {
                            "/dev/mai_touch"
                        } else {
                            port.as_str()
                        };
                        match TouchSerialClient::open(candidate, Duration::from_millis(10)) {
                            Ok(client) => {
                                tc = Some(client);
                                last_zones = None;
                                emit_t(
                                    "noron_touch_status",
                                    serde_json::json!({ "connected": true, "port": candidate }),
                                );
                            }
                            Err(err) => {
                                emit_t(
                                    "noron_touch_status",
                                    serde_json::json!({ "connected": false, "error": err.to_string() }),
                                );
                                thread::sleep(Duration::from_millis(300));
                                continue;
                            }
                        }
                    }

                    if let Some(ref mut client) = tc {
                        match client.read_latest_frame() {
                            Ok(Some(zones)) => {
                                if last_zones.as_ref() != Some(&zones) {
                                    emit_t("noron_touch", serde_json::json!({ "zones": zones }));
                                    last_zones = Some(zones);
                                }
                            }
                            Ok(None) => {}
                            Err(err) => {
                                emit_t(
                                    "noron_touch_status",
                                    serde_json::json!({ "connected": false, "error": err.to_string() }),
                                );
                                tc = None;
                                thread::sleep(Duration::from_millis(200));
                                continue;
                            }
                        }
                    }
                    thread::sleep(Duration::from_millis(2));
                }
            })
        });

        let payload = NoronStatusPayload {
            device: probed.clone(),
            status,
            touch_connected,
            led_connected,
        };

        let mut guard = self.active.lock().map_err(|e| e.to_string())?;
        *guard = Some(ActiveConnection {
            client: client_arc,
            stop,
            _hold: hold,
            ep83_thread: Some(ep83_thread),
            touch_thread,
            device: probed,
        });
        Ok(payload)
    }

    fn with_client<T>(&self, f: impl FnOnce(&mut NoronClient) -> Result<T, String>) -> Result<T, String> {
        let client_arc = {
            let guard = self.active.lock().map_err(|e| e.to_string())?;
            let conn = guard
                .as_ref()
                .ok_or_else(|| "手台未连接".to_string())?;
            Arc::clone(&conn.client)
        };
        let mut client = client_arc.lock().map_err(|e| e.to_string())?;
        f(&mut client)
    }

    pub fn refresh_status(&self) -> Result<NoronStatusPayload, String> {
        let device = {
            let guard = self.active.lock().map_err(|e| e.to_string())?;
            guard
                .as_ref()
                .ok_or_else(|| "手台未连接".to_string())?
                .device
                .clone()
        };
        let status = self.with_client(|c| c.read_status().map_err(|e| e.to_string()))?;
        let serial_nodes = find_serial_nodes();
        Ok(NoronStatusPayload {
            device,
            status,
            touch_connected: serial_nodes.touch_port.is_some(),
            led_connected: serial_nodes.led_port.is_some(),
        })
    }

    pub fn write_sensitivity(&self, values: [u16; 34]) -> Result<[u16; 34], String> {
        self.with_client(|c| {
            c.write_sensitivity(&values).map_err(|e| e.to_string())?;
            thread::sleep(Duration::from_millis(80));
            c.read_sensitivity().map_err(|e| e.to_string())
        })
    }

    pub fn write_touch_delay(&self, sleep: u8, queue_raw: u8) -> Result<TouchDelay, String> {
        self.with_client(|c| {
            c.write_touch_delay(sleep, queue_raw)
                .map_err(|e| e.to_string())?;
            thread::sleep(Duration::from_millis(80));
            c.read_touch_delay().map_err(|e| e.to_string())
        })
    }

    pub fn write_light(&self, brightness: u8, color: [u8; 3]) -> Result<LightConfig, String> {
        self.with_client(|c| {
            c.write_light(brightness, color).map_err(|e| e.to_string())?;
            thread::sleep(Duration::from_millis(80));
            c.read_light().map_err(|e| e.to_string())
        })
    }

    pub fn write_mode(&self, player: Player, mode: DeviceMode) -> Result<(), String> {
        self.with_client(|c| c.write_mode(player, mode).map_err(|e| e.to_string()))?;
        self.disconnect();
        Ok(())
    }

    pub fn test_serial_led(&self, r: u8, g: u8, b: u8) -> Result<(), String> {
        let nodes = find_serial_nodes();
        let port = nodes
            .led_port
            .ok_or_else(|| "未找到 /dev/mai_led".to_string())?;
        let mut led = LedSerialClient::open(&port).map_err(|e| e.to_string())?;
        led.set_color(r, g, b).map_err(|e| e.to_string())
    }
}

impl Drop for NoronSession {
    fn drop(&mut self) {
        self.disconnect();
    }
}

#[allow(dead_code)]
fn _assert_keystate(_k: KeyState) {}
