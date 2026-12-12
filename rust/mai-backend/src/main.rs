mod launcher;
mod watchdog;

use launcher::{GameLauncher, IniUpdate, LaunchRequest};
use noron_native::probe::probe_all;
use noron_native::protocol::{
    decode_sensitivity_cfg, decode_sharecode, encode_sensitivity_cfg, encode_sharecode,
    DeviceMode, Player, TouchDelay,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::fs;
use std::io::{self, BufRead, Write};
use std::sync::{mpsc, Arc, Mutex};
use watchdog::{EventCallback, KeepaliveManager, NoronSession};

#[derive(Deserialize)]
struct RpcRequest {
    id: Option<Value>,
    cmd: String,
    #[serde(default)]
    args: Value,
}

fn print_cli_help() {
    println!(
        "\
mai-backend - mai-linux 无界面后端与快捷启动器

用法:
  mai-backend --stdio-rpc                以标准输入输出 JSON-RPC 模式运行（供 QML 前端调用）
  mai-backend run <sdez|sdgb> [选项]     直接无界面启动游戏
  mai-backend <sdez|sdgb> [选项]         快捷启动（等价于 run <sdez|sdgb>）

快捷启动选项:
  --mode <cab|debug>    启动模式，默认 cab
  --monitor <N>         目标显示器编号，默认 2
  --borderless          无边框窗口
  --virtual-aime        启用虚拟 Aime 读卡器
  --dummy-touch         启用虚拟触摸（无实体触控时）
  --wayland             使用 Wayland 驱动
  --proton-log          输出 Proton 调试日志
  --no-aquamai-patch    跳过 aquamai 内存补丁
  --extra <参数>        附加命令行参数
  -h, --help            显示此帮助信息"
    );
}

fn run_cli_launch(profile: &str, rest: &[String]) -> i32 {
    let mut req = LaunchRequest {
        profile: profile.to_string(),
        mode: "cab".to_string(),
        borderless: false,
        virtual_aime: false,
        dummy_touch: false,
        wayland: false,
        proton_log: false,
        no_aquamai_patch: false,
        monitor: Some(2),
        extra_args: String::new(),
    };

    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--mode" => {
                i += 1;
                let Some(val) = rest.get(i) else {
                    eprintln!("错误: --mode 需要参数 (cab 或 debug)");
                    return 2;
                };
                req.mode = val.clone();
            }
            "--monitor" => {
                i += 1;
                let Some(val) = rest.get(i) else {
                    eprintln!("错误: --monitor 需要数字参数");
                    return 2;
                };
                match val.parse::<i32>() {
                    Ok(n) => req.monitor = Some(n),
                    Err(_) => {
                        eprintln!("错误: --monitor 参数无效: {val}");
                        return 2;
                    }
                }
            }
            "--borderless" => req.borderless = true,
            "--virtual-aime" => req.virtual_aime = true,
            "--dummy-touch" => req.dummy_touch = true,
            "--wayland" => req.wayland = true,
            "--proton-log" => req.proton_log = true,
            "--no-aquamai-patch" => req.no_aquamai_patch = true,
            "--extra" => {
                i += 1;
                let Some(val) = rest.get(i) else {
                    eprintln!("错误: --extra 需要参数");
                    return 2;
                };
                req.extra_args = val.clone();
            }
            other => {
                eprintln!("未知选项: {other}");
                print_cli_help();
                return 2;
            }
        }
        i += 1;
    }

    println!(
        "无界面快捷启动: profile={profile} mode={} monitor={:?}",
        req.mode, req.monitor
    );
    let keepalive = KeepaliveManager::start();
    let noron = NoronSession::new();
    let launcher = Arc::new(GameLauncher::new());
    let launcher_sig = Arc::clone(&launcher);
    let _ = ctrlc::set_handler(move || {
        eprintln!("\n收到中断信号，正在停止游戏进程...");
        let _ = launcher_sig.kill_game();
    });

    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let emit: EventCallback = Arc::new(move |name, payload| {
        if name == "launcher_log" {
            if let Some(line) = payload.get("line").and_then(|v| v.as_str()) {
                println!("{line}");
            }
        } else if name == "launcher_stopped" {
            let _ = stop_tx.send(());
        }
    });

    if let Err(e) = launcher.launch(req, &noron, &keepalive, emit) {
        eprintln!("启动失败: {e}");
        return 1;
    }

    let _ = stop_rx.recv();
    0
}

struct AppState {
    keepalive: KeepaliveManager,
    noron: NoronSession,
    launcher: GameLauncher,
    emit: EventCallback,
}

fn handle_rpc(cmd: &str, args: Value, state: &Arc<AppState>) -> Result<Value, String> {
    match cmd {
        "probe" => serde_json::to_value(probe_all()).map_err(|e| e.to_string()),
        "launcher_state" => {
            serde_json::to_value(state.launcher.list_profiles()?).map_err(|e| e.to_string())
        }
        "launcher_launch" => {
            let lreq: LaunchRequest =
                serde_json::from_value(args).map_err(|e| format!("参数错误: {e}"))?;
            state
                .launcher
                .launch(lreq, &state.noron, &state.keepalive, Arc::clone(&state.emit))?;
            Ok(json!({ "started": true }))
        }
        "launcher_kill" => {
            state.launcher.kill_game()?;
            Ok(json!({ "killed": true }))
        }
        "launcher_restore" => {
            let prof = args
                .get("profile")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "缺少 profile".to_string())?;
            let n = state.launcher.restore_profile(prof)?;
            Ok(json!(n))
        }
        "launcher_set_proton" => {
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "缺少 path".to_string())?;
            let st = state.launcher.set_proton_dir(path)?;
            serde_json::to_value(st).map_err(|e| e.to_string())
        }
        "launcher_add_dir" => {
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "缺少 path".to_string())?;
            let st = state.launcher.add_profile_dir(path)?;
            serde_json::to_value(st).map_err(|e| e.to_string())
        }
        "launcher_list_streaming_assets" => {
            let prof = args
                .get("profile")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "缺少 profile".to_string())?;
            let items = state.launcher.list_streaming_assets(prof)?;
            serde_json::to_value(items).map_err(|e| e.to_string())
        }
        "launcher_read_segatools" => {
            let prof = args
                .get("profile")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "缺少 profile".to_string())?;
            let secs = state.launcher.read_segatools(prof)?;
            serde_json::to_value(secs).map_err(|e| e.to_string())
        }
        "launcher_write_segatools" => {
            let prof = args
                .get("profile")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "缺少 profile".to_string())?;
            let updates: Vec<IniUpdate> = serde_json::from_value(
                args.get("updates")
                    .cloned()
                    .ok_or_else(|| "缺少 updates".to_string())?,
            )
            .map_err(|e| e.to_string())?;
            state.launcher.write_segatools(prof, &updates)?;
            Ok(json!({ "ok": true }))
        }
        "noron_connect" => {
            let sn = args.get("serial").and_then(|v| v.as_str());
            let payload = state
                .noron
                .connect(&state.keepalive, Arc::clone(&state.emit), sn)?;
            serde_json::to_value(payload).map_err(|e| e.to_string())
        }
        "noron_disconnect" => {
            state.noron.disconnect();
            Ok(json!({ "disconnected": true }))
        }
        "noron_refresh" => {
            let payload = state.noron.refresh_status()?;
            serde_json::to_value(payload).map_err(|e| e.to_string())
        }
        "noron_write_sensitivity" => {
            let vec: Vec<u16> = serde_json::from_value(
                args.get("values")
                    .cloned()
                    .ok_or_else(|| "缺少 values".to_string())?,
            )
            .map_err(|e| e.to_string())?;
            let arr: [u16; 34] = vec
                .try_into()
                .map_err(|_| "灵敏度必须为 34 个整数".to_string())?;
            let saved = state.noron.write_sensitivity(arr)?;
            Ok(json!(saved.to_vec()))
        }
        "noron_write_touch_delay" => {
            let sleep = args
                .get("sleep")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| "缺少 sleep".to_string())? as u8;
            let queue_raw = args
                .get("queue_raw")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| "缺少 queue_raw".to_string())? as u8;
            let td = state.noron.write_touch_delay(sleep, queue_raw)?;
            serde_json::to_value(td).map_err(|e| e.to_string())
        }
        "noron_write_light" => {
            let brightness = args
                .get("brightness")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| "缺少 brightness".to_string())? as u8;
            let color: [u8; 3] = serde_json::from_value(
                args.get("color")
                    .cloned()
                    .ok_or_else(|| "缺少 color".to_string())?,
            )
            .map_err(|e| e.to_string())?;
            let light = state.noron.write_light(brightness, color)?;
            serde_json::to_value(light).map_err(|e| e.to_string())
        }
        "noron_write_mode" => {
            let mode_s = args
                .get("mode")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "缺少 mode".to_string())?;
            let player_s = args
                .get("player")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "缺少 player".to_string())?;
            let mode = match mode_s {
                "io4" => DeviceMode::Io4,
                "hid" => DeviceMode::Hid,
                "keyboard" => DeviceMode::Keyboard,
                _ => return Err(format!("未知模式 {mode_s}")),
            };
            let player = match player_s {
                "p1" => Player::P1,
                "p2" => Player::P2,
                _ => return Err(format!("未知玩家 {player_s}")),
            };
            state.noron.write_mode(player, mode)?;
            Ok(json!({ "ok": true }))
        }
        "noron_test_serial_led" => {
            let r = args.get("r").and_then(|v| v.as_u64()).unwrap_or(0) as u8;
            let g = args.get("g").and_then(|v| v.as_u64()).unwrap_or(0) as u8;
            let b = args.get("b").and_then(|v| v.as_u64()).unwrap_or(0) as u8;
            state.noron.test_serial_led(r, g, b)?;
            Ok(json!({ "ok": true }))
        }
        "noron_import_cfg" => {
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "缺少 path".to_string())?;
            let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
            let vals = decode_sensitivity_cfg(&text).map_err(|e| e.to_string())?;
            Ok(json!(vals.to_vec()))
        }
        "noron_export_cfg" => {
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "缺少 path".to_string())?;
            let vec: Vec<u16> = serde_json::from_value(
                args.get("values")
                    .cloned()
                    .ok_or_else(|| "缺少 values".to_string())?,
            )
            .map_err(|e| e.to_string())?;
            let arr: [u16; 34] = vec
                .try_into()
                .map_err(|_| "灵敏度必须为 34 个整数".to_string())?;
            fs::write(path, encode_sensitivity_cfg(&arr)).map_err(|e| e.to_string())?;
            Ok(json!({ "ok": true }))
        }
        "noron_decode_sharecode" => {
            let code = args
                .get("code")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "缺少 code".to_string())?;
            let vals = decode_sharecode(code).map_err(|e| e.to_string())?;
            Ok(json!(vals.to_vec()))
        }
        "noron_encode_sharecode" => {
            let vec: Vec<u16> = serde_json::from_value(
                args.get("values")
                    .cloned()
                    .ok_or_else(|| "缺少 values".to_string())?,
            )
            .map_err(|e| e.to_string())?;
            let arr: [u16; 34] = vec
                .try_into()
                .map_err(|_| "灵敏度必须为 34 个整数".to_string())?;
            let fw_ver = args.get("fw_ver").and_then(|v| v.as_str()).unwrap_or("4.113");
            let sleep = args.get("sleep").and_then(|v| v.as_u64()).unwrap_or(0) as u8;
            let queue_raw = args.get("queue_raw").and_then(|v| v.as_u64()).unwrap_or(0) as u8;
            let ts = args.get("timestamp").and_then(|v| v.as_str()).unwrap_or("");
            let code = encode_sharecode(
                &arr,
                fw_ver,
                TouchDelay { sleep, queue_raw },
                ts,
            )
            .map_err(|e| e.to_string())?;
            Ok(json!(code))
        }
        "shutdown" => {
            state.noron.disconnect();
            let _ = state.launcher.kill_game();
            Ok(json!({ "ok": true }))
        }
        _ => Err(format!("未知命令: {cmd}")),
    }
}

fn run_stdio_rpc() {
    let stdout = Arc::new(Mutex::new(io::stdout()));
    let write_line = |out: &Arc<Mutex<io::Stdout>>, v: Value| {
        if let Ok(mut guard) = out.lock() {
            if let Ok(s) = serde_json::to_string(&v) {
                let _ = writeln!(guard, "{s}");
                let _ = guard.flush();
            }
        }
    };

    let out_ev = Arc::clone(&stdout);
    let emit: EventCallback = Arc::new(move |name, payload| {
        write_line(
            &out_ev,
            json!({
                "type": "event",
                "name": name,
                "payload": payload,
            }),
        );
    });

    let state = Arc::new(AppState {
        keepalive: KeepaliveManager::start(),
        noron: NoronSession::new(),
        launcher: GameLauncher::new(),
        emit,
    });

    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: RpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                write_line(
                    &stdout,
                    json!({ "type": "resp", "id": Value::Null, "ok": false, "err": format!("JSON 解析失败: {e}") }),
                );
                continue;
            }
        };
        let is_shutdown = req.cmd == "shutdown";
        let resp = match handle_rpc(&req.cmd, req.args, &state) {
            Ok(data) => json!({ "type": "resp", "id": req.id, "ok": true, "data": data }),
            Err(err) => json!({ "type": "resp", "id": req.id, "ok": false, "err": err }),
        };
        write_line(&stdout, resp);
        if is_shutdown {
            break;
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        print_cli_help();
        return;
    }

    if args[0] == "--stdio-rpc" {
        run_stdio_rpc();
        return;
    }

    let (profile, rest) = if args[0] == "run" {
        if args.len() < 2 {
            eprintln!("错误: `run` 需要指定配置名 (`sdez` 或 `sdgb`)");
            print_cli_help();
            std::process::exit(2);
        }
        (args[1].to_lowercase(), &args[2..])
    } else if args[0].eq_ignore_ascii_case("sdez") || args[0].eq_ignore_ascii_case("sdgb") {
        (args[0].to_lowercase(), &args[1..])
    } else {
        eprintln!("未知参数: {}", args[0]);
        print_cli_help();
        std::process::exit(2);
    };

    if profile != "sdez" && profile != "sdgb" {
        eprintln!("错误: 不支持的配置 `{profile}`，请使用 `sdez` 或 `sdgb`");
        std::process::exit(2);
    }

    std::process::exit(run_cli_launch(&profile, rest));
}
