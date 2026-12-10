use clap::{Args, Parser, Subcommand, ValueEnum};
use noron_native::hid::{Adx3UsbTransport, NoronClient};
use noron_native::probe::{
    find_conflicting_processes, find_serial_nodes, probe_all, probe_devices, ProbedDevice,
};
use noron_native::protocol::{
    decode_sensitivity_cfg, decode_sharecode, encode_sensitivity_cfg, encode_sharecode,
    resolve_zone_spec, sensitivity_to_map, sensitivity_zone_index, DeviceMode, Player,
    SensitivityPreset, TouchDelay, SENSITIVITY_ZONES,
};
use noron_native::serial::{LedSerialClient, TouchSerialClient};
use serde::Serialize;
use std::fs;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Parser)]
#[command(name = "noron-native", version, about = "Native Linux ADX3 / Noron CLI")]
struct Cli {
    /// Ignore running Sinmai / amdaemon / keepalive / bridge conflict check
    #[arg(long, global = true)]
    force: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Detect ADX3 USB/hidraw/serial nodes and conflicting processes
    Probe {
        #[arg(long)]
        json: bool,
    },
    /// Read full ADX3 status (mode, firmware, touch delay, RGB light, 34-zone sensitivity)
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Query or switch ADX3 mode / player
    Mode {
        #[arg(long = "set", value_enum)]
        set_mode: Option<ModeArg>,
        #[arg(long, value_enum)]
        player: Option<PlayerArg>,
    },
    /// Query or set cabinet RGB light (or test /dev/mai_led serial board)
    Led {
        #[arg(long)]
        brightness: Option<u8>,
        #[arg(long, value_name = "R,G,B")]
        color: Option<String>,
        #[arg(long, value_name = "R,G,B")]
        serial_rgb: Option<String>,
    },
    /// Query or set touch panel delay (sleep and queue in 0.25ms steps)
    TouchDelay(TouchDelayArgs),
    /// Read, modify, preset, or import/export 34-zone sensitivity (.cfg / sharecode / JSON)
    Sensitivity(SensitivityArgs),
    /// Live terminal monitor for HID buttons and/or serial touch zones (Ctrl-C to exit)
    TestInput {
        #[arg(long)]
        keys: bool,
        #[arg(long)]
        touch: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum ModeArg {
    Io4,
    Hid,
    Keyboard,
}

impl From<ModeArg> for DeviceMode {
    fn from(val: ModeArg) -> Self {
        match val {
            ModeArg::Io4 => DeviceMode::Io4,
            ModeArg::Hid => DeviceMode::Hid,
            ModeArg::Keyboard => DeviceMode::Keyboard,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum PlayerArg {
    P1,
    P2,
}

impl From<PlayerArg> for Player {
    fn from(val: PlayerArg) -> Self {
        match val {
            PlayerArg::P1 => Player::P1,
            PlayerArg::P2 => Player::P2,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum PresetArg {
    VeryLow,
    Low,
    Medium,
    High,
    VeryHigh,
}

impl From<PresetArg> for SensitivityPreset {
    fn from(val: PresetArg) -> Self {
        match val {
            PresetArg::VeryLow => SensitivityPreset::VeryLow,
            PresetArg::Low => SensitivityPreset::Low,
            PresetArg::Medium => SensitivityPreset::Medium,
            PresetArg::High => SensitivityPreset::High,
            PresetArg::VeryHigh => SensitivityPreset::VeryHigh,
        }
    }
}

#[derive(Args)]
struct TouchDelayArgs {
    #[arg(long)]
    sleep: Option<u8>,
    #[arg(long, conflicts_with = "queue_raw")]
    queue_ms: Option<f32>,
    #[arg(long, conflicts_with = "queue_ms")]
    queue_raw: Option<u8>,
}

#[derive(Args)]
struct SensitivityArgs {
    #[arg(long)]
    json: bool,
    #[arg(long, value_enum)]
    preset: Option<PresetArg>,
    #[arg(long = "set", value_name = "ZONE=VAL")]
    sets: Vec<String>,
    /// Add/subtract delta across selected --zones (Noron "同增同减" mode)
    #[arg(long, allow_hyphen_values = true)]
    add_sub: Option<i32>,
    /// Set uniform value across selected --zones (Noron "统一设值" mode)
    #[arg(long)]
    uniform: Option<u16>,
    /// Target zones for --add-sub / --uniform (e.g. "all", "a,b", "a1,d1")
    #[arg(long, default_value = "all")]
    zones: String,
    #[arg(long, value_name = "FILE")]
    export_cfg: Option<String>,
    #[arg(long, value_name = "FILE")]
    import_cfg: Option<String>,
    #[arg(long)]
    export_sharecode: bool,
    #[arg(long, value_name = "CODE")]
    import_sharecode: Option<String>,
}

fn ensure_no_conflicts(force: bool) -> Result<(), String> {
    if force {
        return Ok(());
    }
    let conflicts = find_conflicting_processes();
    if conflicts.is_empty() {
        return Ok(());
    }
    let lines: Vec<String> = conflicts
        .iter()
        .map(|c| format!("  PID {} ({}): {}", c.pid, c.marker, c.cmdline))
        .collect();
    Err(format!(
        "Conflicting process(es) active; stop them first or pass --force:\n{}",
        lines.join("\n")
    ))
}

fn select_hid_device(force: bool) -> Result<ProbedDevice, String> {
    ensure_no_conflicts(force)?;
    let all = probe_devices();
    if let Some(dev) = all.iter().find(|d| d.usb_interface.is_some()) {
        return Ok(dev.clone());
    }
    if all.iter().any(|d| d.is_dfu) {
        return Err(
            "ADX3 detected in DFU Bootloader mode (0e8f:8901). OTA flashing is disabled in noron-native; replug or use Noron.exe."
                .into(),
        );
    }
    Err("No supported ADX3 USB controller (0ca3:0021/0022, 2e3c/2e4c:5750, or 2e3c:5767/5768) detected.".into())
}

fn parse_rgb(spec: &str) -> Result<[u8; 3], String> {
    let parts: Vec<&str> = spec.split(',').map(|s| s.trim()).collect();
    if parts.len() != 3 {
        return Err(format!("Expected R,G,B (3 integers), got '{spec}'"));
    }
    let mut rgb = [0u8; 3];
    for (i, p) in parts.iter().enumerate() {
        rgb[i] = p
            .parse::<u8>()
            .map_err(|_| format!("Invalid RGB channel '{p}' (expected 0..255)"))?;
    }
    Ok(rgb)
}

fn print_sensitivity_table(values: &[u16; 34]) {
    let map = sensitivity_to_map(values);
    for prefix in ["a", "b", "c", "d", "e"] {
        let mut row: Vec<String> = SENSITIVITY_ZONES
            .iter()
            .filter(|z| z.starts_with(prefix))
            .map(|&z| format!("{}={}", z.to_ascii_uppercase(), map[z]))
            .collect();
        row.sort();
        println!("  {}", row.join("  "));
    }
}

fn run_probe(json_out: bool) -> Result<(), String> {
    let report = probe_all();
    if json_out {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    println!("== ADX3 USB Devices ==");
    if report.devices.is_empty() {
        println!("  (none detected)");
    }
    for d in &report.devices {
        println!(
            "  [{:04x}:{:04x}] {} | bus={:03} addr={:03} if={:?} | sn={} | hidraw={} | serial={}",
            d.vid,
            d.pid,
            d.label,
            d.bus,
            d.address,
            d.usb_interface,
            if d.serial_number.is_empty() {
                "-"
            } else {
                &d.serial_number
            },
            if d.hidraw_paths.is_empty() {
                "-".to_string()
            } else {
                d.hidraw_paths.join(",")
            },
            if d.serial_ports.is_empty() {
                "-".to_string()
            } else {
                d.serial_ports.join(",")
            },
        );
    }

    println!("== Serial Symlinks ==");
    println!(
        "  touch: {} -> {}",
        report.serial.touch_port.as_deref().unwrap_or("(missing)"),
        report.serial.touch_target.as_deref().unwrap_or("-")
    );
    println!(
        "  led:   {} -> {}",
        report.serial.led_port.as_deref().unwrap_or("(missing)"),
        report.serial.led_target.as_deref().unwrap_or("-")
    );

    println!("== Conflicting Processes ==");
    if report.conflicts.is_empty() {
        println!("  (none)");
    }
    for c in &report.conflicts {
        println!("  PID {} [{}]: {}", c.pid, c.marker, c.cmdline);
    }
    Ok(())
}

fn run_status(force: bool, json_out: bool) -> Result<(), String> {
    let dev = select_hid_device(force)?;
    let transport = Adx3UsbTransport::open(&dev).map_err(|e| e.to_string())?;
    let mut client = NoronClient::new(transport);
    let status = client.read_status().map_err(|e| e.to_string())?;
    let sens_arr: [u16; 34] = status
        .sensitivity
        .as_slice()
        .try_into()
        .map_err(|_| "Unexpected sensitivity length".to_string())?;

    if json_out {
        #[derive(Serialize)]
        struct JsonStatus<'a> {
            device: &'a ProbedDevice,
            mode_info: &'a noron_native::protocol::ModeInfo,
            touch_delay: &'a TouchDelay,
            light: &'a noron_native::protocol::LightConfig,
            sensitivity: std::collections::BTreeMap<String, u16>,
        }
        let payload = JsonStatus {
            device: &dev,
            mode_info: &status.mode_info,
            touch_delay: &status.touch_delay,
            light: &status.light,
            sensitivity: sensitivity_to_map(&sens_arr),
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    println!(
        "Device:      {} ({:04x}:{:04x}) sn={}",
        dev.label,
        dev.vid,
        dev.pid,
        if dev.serial_number.is_empty() {
            "-"
        } else {
            &dev.serial_number
        }
    );
    println!(
        "Mode:        {} {}",
        status.mode_info.player.label(),
        status.mode_info.mode.label()
    );
    println!(
        "Firmware:    {} (HW={}, UUID={}, queue_delay_supported={})",
        status.mode_info.fw_ver,
        status.mode_info.hw_ver,
        status.mode_info.uuid,
        status.mode_info.supports_queue_delay()
    );
    println!(
        "TouchDelay:  sleep={}, queue_raw={} ({:.2} ms)",
        status.touch_delay.sleep,
        status.touch_delay.queue_raw,
        status.touch_delay.queue_ms()
    );
    println!(
        "Light:       brightness={}, rgb={:?}",
        status.light.brightness, status.light.color
    );
    println!("Sensitivity:");
    print_sensitivity_table(&sens_arr);
    Ok(())
}

fn run_mode(force: bool, set_mode: Option<ModeArg>, player: Option<PlayerArg>) -> Result<(), String> {
    let dev = select_hid_device(force)?;
    let transport = Adx3UsbTransport::open(&dev).map_err(|e| e.to_string())?;
    let mut client = NoronClient::new(transport);
    let info = client.read_mode().map_err(|e| e.to_string())?;
    if set_mode.is_none() && player.is_none() {
        println!(
            "{} {} (FW {}, HW {}, UUID {})",
            info.player.label(),
            info.mode.label(),
            info.fw_ver,
            info.hw_ver,
            info.uuid
        );
        return Ok(());
    }
    let target_mode = set_mode.map(DeviceMode::from).unwrap_or(info.mode);
    let target_player = player.map(Player::from).unwrap_or(info.player);
    client
        .write_mode(target_player, target_mode)
        .map_err(|e| e.to_string())?;
    println!(
        "Mode write sent: {} {} (device will re-enumerate)",
        target_player.label(),
        target_mode.label()
    );
    Ok(())
}

fn run_led(
    force: bool,
    brightness: Option<u8>,
    color: Option<String>,
    serial_rgb: Option<String>,
) -> Result<(), String> {
    if let Some(rgb_spec) = serial_rgb {
        ensure_no_conflicts(force)?;
        let nodes = find_serial_nodes();
        let port = nodes
            .led_port
            .ok_or_else(|| "/dev/mai_led not found".to_string())?;
        let [r, g, b] = parse_rgb(&rgb_spec)?;
        let mut led = LedSerialClient::open(&port).map_err(|e| e.to_string())?;
        led.set_color(r, g, b).map_err(|e| e.to_string())?;
        println!("Sent serial LED RGB ({r}, {g}, {b}) to {port}");
        return Ok(());
    }

    let dev = select_hid_device(force)?;
    let transport = Adx3UsbTransport::open(&dev).map_err(|e| e.to_string())?;
    let mut client = NoronClient::new(transport);
    let cur = client.read_light().map_err(|e| e.to_string())?;
    if brightness.is_none() && color.is_none() {
        println!(
            "brightness={}, color={},{},{}",
            cur.brightness, cur.color[0], cur.color[1], cur.color[2]
        );
        return Ok(());
    }
    let next_brightness = brightness.unwrap_or(cur.brightness);
    let next_color = match color {
        Some(spec) => parse_rgb(&spec)?,
        None => cur.color,
    };
    client
        .write_light(next_brightness, next_color)
        .map_err(|e| e.to_string())?;
    thread::sleep(Duration::from_millis(100));
    let updated = client.read_light().map_err(|e| e.to_string())?;
    println!(
        "Updated light: brightness={}, color={:?}",
        updated.brightness, updated.color
    );
    Ok(())
}

fn run_touch_delay(force: bool, args: TouchDelayArgs) -> Result<(), String> {
    let dev = select_hid_device(force)?;
    let transport = Adx3UsbTransport::open(&dev).map_err(|e| e.to_string())?;
    let mut client = NoronClient::new(transport);
    let cur = client.read_touch_delay().map_err(|e| e.to_string())?;
    if args.sleep.is_none() && args.queue_ms.is_none() && args.queue_raw.is_none() {
        println!(
            "sleep={}, queue_raw={} ({:.2} ms)",
            cur.sleep,
            cur.queue_raw,
            cur.queue_ms()
        );
        return Ok(());
    }
    let sleep = args.sleep.unwrap_or(cur.sleep);
    let queue_raw = if let Some(ms) = args.queue_ms {
        TouchDelay::queue_raw_from_ms(ms)
    } else if let Some(raw) = args.queue_raw {
        raw
    } else {
        cur.queue_raw
    };
    client
        .write_touch_delay(sleep, queue_raw)
        .map_err(|e| e.to_string())?;
    thread::sleep(Duration::from_millis(100));
    let updated = client.read_touch_delay().map_err(|e| e.to_string())?;
    println!(
        "Updated touch delay: sleep={}, queue_raw={} ({:.2} ms)",
        updated.sleep,
        updated.queue_raw,
        updated.queue_ms()
    );
    Ok(())
}

fn run_sensitivity(force: bool, args: SensitivityArgs) -> Result<(), String> {
    let dev = select_hid_device(force)?;
    let transport = Adx3UsbTransport::open(&dev).map_err(|e| e.to_string())?;
    let mut client = NoronClient::new(transport);

    let mut pending: Option<[u16; 34]> = if let Some(preset) = args.preset {
        Some(SensitivityPreset::from(preset).values())
    } else if let Some(ref path) = args.import_cfg {
        let text = fs::read_to_string(path).map_err(|e| format!("Read {path}: {e}"))?;
        Some(decode_sensitivity_cfg(&text).map_err(|e| e.to_string())?)
    } else if let Some(ref code) = args.import_sharecode {
        Some(decode_sharecode(code).map_err(|e| e.to_string())?)
    } else {
        None
    };

    let has_edits = !args.sets.is_empty() || args.add_sub.is_some() || args.uniform.is_some();
    if has_edits {
        let mut vals = match pending {
            Some(v) => v,
            None => client.read_sensitivity().map_err(|e| e.to_string())?,
        };
        let target_indices = resolve_zone_spec(&args.zones).map_err(|e| e.to_string())?;
        if let Some(u) = args.uniform {
            for &idx in &target_indices {
                vals[idx] = u;
            }
        }
        if let Some(delta) = args.add_sub {
            for &idx in &target_indices {
                let next = (vals[idx] as i32 + delta).clamp(0, 1000);
                vals[idx] = next as u16;
            }
        }
        for item in &args.sets {
            let (zone, raw_val) = item
                .split_once('=')
                .ok_or_else(|| format!("Expected ZONE=VALUE, got '{item}'"))?;
            let idx = sensitivity_zone_index(zone).map_err(|e| e.to_string())?;
            let val = raw_val
                .trim()
                .parse::<u16>()
                .map_err(|_| format!("Invalid uint16 sensitivity '{raw_val}'"))?;
            vals[idx] = val;
        }
        pending = Some(vals);
    }

    if let Some(vals) = pending {
        client.write_sensitivity(&vals).map_err(|e| e.to_string())?;
        thread::sleep(Duration::from_millis(100));
    }

    let values = client.read_sensitivity().map_err(|e| e.to_string())?;

    if let Some(ref path) = args.export_cfg {
        fs::write(path, encode_sensitivity_cfg(&values))
            .map_err(|e| format!("Write {path}: {e}"))?;
        println!("Exported .cfg sensitivity to {path}");
        return Ok(());
    }
    if args.export_sharecode {
        let info = client.read_mode().map_err(|e| e.to_string())?;
        let td = client.read_touch_delay().map_err(|e| e.to_string())?;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs().to_string())
            .unwrap_or_else(|_| "0".to_string());
        let code = encode_sharecode(&values, &info.fw_ver, td, &ts).map_err(|e| e.to_string())?;
        println!("{code}");
        return Ok(());
    }
    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&sensitivity_to_map(&values))
                .map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    print_sensitivity_table(&values);
    Ok(())
}

fn run_test_input(force: bool, keys: bool, touch: bool) -> Result<(), String> {
    let want_keys = keys || (!keys && !touch);
    let want_touch = touch || (!keys && !touch);

    let running = Arc::new(AtomicBool::new(true));
    let r_flag = Arc::clone(&running);
    ctrlc::set_handler(move || {
        r_flag.store(false, Ordering::SeqCst);
    })
    .map_err(|e| e.to_string())?;

    let client = if want_keys {
        let dev = select_hid_device(force)?;
        let transport = Adx3UsbTransport::open(&dev).map_err(|e| e.to_string())?;
        Some(NoronClient::new(transport))
    } else {
        None
    };

    let touch_port_path = if want_touch {
        ensure_no_conflicts(force)?;
        let nodes = find_serial_nodes();
        match nodes.touch_port {
            Some(port) => Some(port),
            None => {
                if !want_keys {
                    return Err("/dev/mai_touch not found".into());
                }
                eprintln!("Warning: /dev/mai_touch not found; monitoring HID keys only.");
                None
            }
        }
    } else {
        None
    };

    println!("Monitoring ADX3 inputs (Ctrl-C to exit)...");
    let _ = io::stdout().flush();

    thread::scope(|s| -> Result<(), String> {
        let key_handle = client.map(|c| {
            let run_flag = Arc::clone(&running);
            s.spawn(move || -> Result<(), String> {
                let mut last_keys: Option<Vec<&'static str>> = None;
                while run_flag.load(Ordering::SeqCst) {
                    match c.read_keys(Duration::from_millis(5)) {
                        Ok(Some(ks)) => {
                            let pressed = ks.pressed_names();
                            if last_keys.as_ref() != Some(&pressed) {
                                println!(
                                    "[KEYS]  {}",
                                    if pressed.is_empty() {
                                        "(none)".to_string()
                                    } else {
                                        pressed.join(", ")
                                    }
                                );
                                let _ = io::stdout().flush();
                                last_keys = Some(pressed);
                            }
                        }
                        Ok(None) => {}
                        Err(e) => {
                            run_flag.store(false, Ordering::SeqCst);
                            return Err(e.to_string());
                        }
                    }
                }
                Ok(())
            })
        });

        let touch_handle = touch_port_path.map(|port| {
            let run_flag = Arc::clone(&running);
            s.spawn(move || -> Result<(), String> {
                let mut tc = match TouchSerialClient::open(&port, Duration::from_millis(10)) {
                    Ok(tc) => tc,
                    Err(e) => {
                        run_flag.store(false, Ordering::SeqCst);
                        return Err(e.to_string());
                    }
                };
                let mut last_zones: Option<Vec<&'static str>> = None;
                while run_flag.load(Ordering::SeqCst) {
                    match tc.read_latest_frame() {
                        Ok(Some(zones)) => {
                            if last_zones.as_ref() != Some(&zones) {
                                let upper: Vec<String> =
                                    zones.iter().map(|z| z.to_ascii_uppercase()).collect();
                                println!(
                                    "[TOUCH] {}",
                                    if upper.is_empty() {
                                        "(none)".to_string()
                                    } else {
                                        upper.join(", ")
                                    }
                                );
                                let _ = io::stdout().flush();
                                last_zones = Some(zones);
                            }
                        }
                        Ok(None) => {}
                        Err(e) => {
                            run_flag.store(false, Ordering::SeqCst);
                            return Err(e.to_string());
                        }
                    }
                }
                Ok(())
            })
        });

        let key_res = match key_handle {
            Some(h) => h.join().map_err(|_| "Key monitor thread panicked".to_string())?,
            None => Ok(()),
        };
        let touch_res = match touch_handle {
            Some(h) => h.join().map_err(|_| "Touch monitor thread panicked".to_string())?,
            None => Ok(()),
        };

        if let Err(err) = key_res {
            running.store(false, Ordering::SeqCst);
            return Err(err);
        }
        if let Err(err) = touch_res {
            running.store(false, Ordering::SeqCst);
            return Err(err);
        }
        Ok(())
    })
}

fn main() {
    let cli = Cli::parse();
    let res = match cli.command {
        Commands::Probe { json } => run_probe(json),
        Commands::Status { json } => run_status(cli.force, json),
        Commands::Mode { set_mode, player } => run_mode(cli.force, set_mode, player),
        Commands::Led {
            brightness,
            color,
            serial_rgb,
        } => run_led(cli.force, brightness, color, serial_rgb),
        Commands::TouchDelay(args) => run_touch_delay(cli.force, args),
        Commands::Sensitivity(args) => run_sensitivity(cli.force, args),
        Commands::TestInput { keys, touch } => run_test_input(cli.force, keys, touch),
    };
    if let Err(err) = res {
        eprintln!("Error: {err}");
        std::process::exit(1);
    }
}
