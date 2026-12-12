//! Native Rust game launcher backend (ports maimai-launcher.py core logic for SDEZ / SDGB).

use crate::watchdog::{EventCallback, KeepaliveManager, NoronSession};
use noron_native::probe::probe_devices;
use noron_native::protocol::DeviceMode;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs as unix_fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const BACKUP_SUFFIX: &str = ".maimai_launcher.bak";

fn home_dir() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
}

fn data_dir() -> PathBuf {
    if let Ok(v) = std::env::var("MAI_DATA_DIR") {
        if !v.trim().is_empty() {
            return PathBuf::from(v);
        }
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("mai-linux");
        }
    }
    home_dir().join(".local/share/mai-linux")
}

fn config_path() -> PathBuf {
    if let Ok(v) = std::env::var("MAI_CONFIG_PATH") {
        if !v.trim().is_empty() {
            return PathBuf::from(v);
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("mai-linux/config.toml");
        }
    }
    home_dir().join(".config/mai-linux/config.toml")
}

fn default_compat_dir() -> PathBuf {
    data_dir().join("compatdata")
}

fn default_steam_dir() -> PathBuf {
    home_dir().join(".local/share/Steam")
}

fn has_sinmai_process() -> bool {
    let Ok(entries) = fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(s) = name.to_str() else { continue };
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        if let Ok(raw) = fs::read(entry.path().join("cmdline")) {
            if let Some(first_arg) = raw.split(|&b| b == 0).next() {
                let exe = String::from_utf8_lossy(first_arg).to_ascii_lowercase();
                if exe.ends_with("sinmai.exe") {
                    return true;
                }
            }
        }
    }
    false
}

#[derive(Debug, Clone, Serialize)]
pub struct StreamingAssetEntry {
    pub name: String,
    pub is_dir: bool,
    pub path: String,
    pub version: String,
    pub item_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct IniEntry {
    pub key: String,
    pub value: String,
    pub comment: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct IniSection {
    pub section: String,
    pub entries: Vec<IniEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IniUpdate {
    pub section: String,
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GameProfileInfo {
    pub id: String,
    pub path: String,
    pub exists: bool,
    pub writable: bool,
    pub game_id: String,
    pub version: String,
    pub display_version: String,
    pub amdaemon_configs: Vec<String>,
    pub sinmai_args: Vec<String>,
    pub has_backups: bool,
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim().to_string())
}

fn parse_version_xml(xml: &str) -> Option<(u32, u32, u32)> {
    let ver_start = xml.find("<version>")?;
    let slice = &xml[ver_start..];
    let maj = extract_xml_tag(slice, "major")?.parse::<u32>().ok()?;
    let min = extract_xml_tag(slice, "minor")?.parse::<u32>().ok()?;
    let rel = extract_xml_tag(slice, "release")
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    Some((maj, min, rel))
}

fn detect_game_id_and_version(pkg: &Path, profile_id: &str) -> (String, String, String) {
    let mut game_id = None;
    if let Ok(ini) = fs::read_to_string(pkg.join("segatools.ini")) {
        for line in ini.lines() {
            let t = line.trim();
            if t.starts_with(';') || t.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = t.split_once('=') {
                if k.trim().eq_ignore_ascii_case("GameID") {
                    let val = v.trim().to_ascii_lowercase();
                    if matches!(val.as_str(), "sdez" | "sdga" | "sdgb") {
                        game_id = Some(val);
                        break;
                    }
                }
            }
        }
    }
    let resolved_id = game_id.unwrap_or_else(|| {
        let combined = format!("{} {}", profile_id, pkg.display()).to_ascii_lowercase();
        if combined.contains("sdga") {
            "sdga".to_string()
        } else if combined.contains("sdgb") {
            "sdgb".to_string()
        } else {
            "sdez".to_string()
        }
    });

    let mut best_ver: Option<(u32, u32, u32)> = None;
    let sa_dir = pkg.join("Sinmai_Data/StreamingAssets");
    if let Ok(entries) = fs::read_dir(&sa_dir) {
        for entry in entries.flatten() {
            let dc = entry.path().join("DataConfig.xml");
            if dc.is_file() {
                if let Ok(xml) = fs::read_to_string(&dc) {
                    if let Some(v) = parse_version_xml(&xml) {
                        if best_ver.map_or(true, |cur| v > cur) {
                            best_ver = Some(v);
                        }
                    }
                }
            }
        }
    }
    if best_ver.is_none() {
        if let Ok(xml) = fs::read_to_string(sa_dir.join("RomConfig.xml")) {
            best_ver = parse_version_xml(&xml);
        }
    }

    let (version, display_version) = if let Some((maj, min, rel)) = best_ver {
        let region_tag = match resolved_id.as_str() {
            "sdgb" => "CN",
            "sdga" => "EX",
            _ => "",
        };
        let suffix = if rel >= 1 && rel <= 26 {
            format!("-{}", (b'A' + (rel as u8 - 1)) as char)
        } else {
            String::new()
        };
        (
            format!("{maj}.{min:02}"),
            format!("Ver.{region_tag}{maj}.{min:02}{suffix}"),
        )
    } else {
        (String::new(), String::new())
    };

    (resolved_id, version, display_version)
}

#[derive(Debug, Clone, Deserialize)]
pub struct LaunchRequest {
    pub profile: String,
    pub mode: String, // "cab" | "debug"
    pub borderless: bool,
    pub virtual_aime: bool,
    pub dummy_touch: bool,
    pub wayland: bool,
    pub proton_log: bool,
    pub no_aquamai_patch: bool,
    pub monitor: Option<i32>,
    pub extra_args: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProtonVersionInfo {
    pub name: String,
    pub path: String,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LauncherState {
    pub running: bool,
    pub active_profile: Option<String>,
    pub active_mode: Option<String>,
    pub active_proton_dir: String,
    pub proton_versions: Vec<ProtonVersionInfo>,
    pub profiles: Vec<GameProfileInfo>,
}

struct RunningGame {
    profile_dir: PathBuf,
    am_pid: Option<u32>,
    sinmai_pid: Option<u32>,
    stop_requested: Arc<AtomicBool>,
}

pub struct GameLauncher {
    state: Arc<Mutex<Option<RunningGame>>>,
    active_meta: Arc<Mutex<Option<(String, String)>>>,
}

impl Default for GameLauncher {
    fn default() -> Self {
        Self::new()
    }
}

impl GameLauncher {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(None)),
            active_meta: Arc::new(Mutex::new(None)),
        }
    }

    fn ensure_config_exists() -> Result<(), String> {
        let p = config_path();
        if p.is_file() {
            return Ok(());
        }
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let steam_dir = default_steam_dir().to_string_lossy().into_owned();
        let compat_dir = default_compat_dir().to_string_lossy().into_owned();
        let detected = Self::discover_proton_dirs("");
        let proton_dir = detected
            .first()
            .map(|v| v.path.as_str())
            .unwrap_or("/usr/share/steam/compatibilitytools.d/proton-ge-custom");
        let default_toml = format!(
            "\
# mai-linux auto-generated configuration (fresh install)

[runtime]
proton_dir = \"{proton_dir}\"
steam_dir = \"{steam_dir}\"
compat_data_dir = \"{compat_dir}\"
winedlloverrides = \"version=n,b\"
openssl_ia32cap = \"~0x200000200000000\"
pipewire_latency = \"128/48000\"
amdaemon_startup_delay = 2.0
proton_log = false
extra_env = {{ PROTON_ENABLE_HIDRAW = \"0x0CA3/0x0021,0x2E3C/0x5750,0xF822/0x0148\", PULSE_LATENCY_MSEC = \"10\", PIPEWIRE_QUANTUM = \"128/48000\", STAGING_AUDIO_PERIOD = \"26667\", STAGING_AUDIO_DURATION = \"100000\", DXVK_CONFIG = \"dxgi.maxFrameLatency=1;dxgi.syncInterval=0\", __GL_MaxFramesAllowed = \"1\" }}

[hardware]
enable_hidraw = true
hidraw_devices = []

[hardware.com_ports]
com1 = \"/dev/mai_aime\"
com3 = \"/dev/mai_touch\"
com21 = \"/dev/mai_led\"
"
        );
        fs::write(&p, default_toml)
            .map_err(|e| format!("创建默认配置 {} 失败: {e}", p.display()))
    }

    fn load_toml() -> Result<toml::Value, String> {
        Self::ensure_config_exists()?;
        let p = config_path();
        let raw = fs::read_to_string(&p)
            .map_err(|e| format!("读取 {} 失败: {e}", p.display()))?;
        toml::from_str::<toml::Value>(&raw)
            .map_err(|e| format!("解析 {} 失败: {e}", p.display()))
    }

    fn check_writable(dir: &Path) -> bool {
        if !dir.is_dir() {
            return false;
        }
        let probe = dir.join(".maimai_write_test.tmp");
        match fs::write(&probe, b"ok") {
            Ok(_) => {
                let _ = fs::remove_file(&probe);
                true
            }
            Err(_) => false,
        }
    }

    fn resolve_amdaemon_configs(pkg_dir: &Path, val: Option<&toml::Value>) -> Vec<String> {
        if let Some(arr) = val.and_then(|v| v.as_array()) {
            let list: Vec<String> = arr
                .iter()
                .filter_map(|x| x.as_str().map(String::from))
                .filter(|name| pkg_dir.join(name).is_file())
                .collect();
            if !list.is_empty() {
                return list;
            }
        }
        let mut out = Vec::new();
        for name in ["config_common.json", "config_server.json", "config_client.json"] {
            if pkg_dir.join(name).is_file() {
                out.push(name.to_string());
            }
        }
        out
    }

    fn discover_proton_dirs(active_dir: &str) -> Vec<ProtonVersionInfo> {
        let mut search_roots: Vec<PathBuf> = vec![
            PathBuf::from("/usr/share/steam/compatibilitytools.d"),
        ];
        if let Ok(home) = std::env::var("HOME") {
            let h = PathBuf::from(home);
            search_roots.push(h.join(".local/share/Steam/compatibilitytools.d"));
            search_roots.push(h.join(".local/share/Steam/steamapps/common"));
        }

        let mut list = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for root in search_roots {
            let Ok(entries) = fs::read_dir(&root) else {
                continue;
            };
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() || !p.join("proton").is_file() {
                    continue;
                }
                let path_str = p.to_string_lossy().into_owned();
                if !seen.insert(path_str.clone()) {
                    continue;
                }
                let name = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&path_str)
                    .to_string();
                let selected = path_str == active_dir;
                list.push(ProtonVersionInfo {
                    name,
                    path: path_str,
                    selected,
                });
            }
        }
        if !active_dir.is_empty() && !seen.contains(active_dir) {
            list.insert(
                0,
                ProtonVersionInfo {
                    name: Path::new(active_dir)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(active_dir)
                        .to_string(),
                    path: active_dir.to_string(),
                    selected: true,
                },
            );
        }
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    }

    pub fn set_proton_dir(&self, new_dir: &str) -> Result<LauncherState, String> {
        let p = Path::new(new_dir);
        if !p.join("proton").is_file() {
            return Err(format!("无效的 Proton 目录（缺少 proton 脚本）: {new_dir}"));
        }
        Self::ensure_config_exists()?;
        let cfg_p = config_path();
        let raw = fs::read_to_string(&cfg_p)
            .map_err(|e| format!("读取 {} 失败: {e}", cfg_p.display()))?;
        let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
        let mut out_lines = Vec::new();
        let mut in_runtime = false;
        let mut replaced = false;
        for line in raw.lines() {
            let t = line.trim();
            if t.starts_with('[') && t.ends_with(']') {
                in_runtime = t == "[runtime]";
                out_lines.push(line.to_string());
                continue;
            }
            if in_runtime && !t.starts_with('#') {
                if let Some((k, _)) = t.split_once('=') {
                    if k.trim() == "proton_dir" {
                        out_lines.push(format!("proton_dir = \"{new_dir}\""));
                        replaced = true;
                        continue;
                    }
                }
            }
            out_lines.push(line.to_string());
        }
        if !replaced {
            return Err("config.toml 中未找到 [runtime] proton_dir".into());
        }
        let mut updated = out_lines.join(nl);
        updated.push_str(nl);
        fs::write(&cfg_p, updated)
            .map_err(|e| format!("写入 {} 失败: {e}", cfg_p.display()))?;
        self.list_profiles()
    }

    pub fn add_profile_dir(&self, raw_dir: &str) -> Result<LauncherState, String> {
        let p = Path::new(raw_dir);
        let pkg_dir = if p.join("Sinmai.exe").is_file() && p.join("amdaemon.exe").is_file() {
            p.to_path_buf()
        } else if p.join("Package").join("Sinmai.exe").is_file()
            && p.join("Package").join("amdaemon.exe").is_file()
        {
            p.join("Package")
        } else {
            return Err("所选目录（或其 Package 子目录）下未找到 Sinmai.exe 与 amdaemon.exe".into());
        };

        let pkg_str = pkg_dir.to_string_lossy().into_owned();
        let lower = pkg_str.to_ascii_lowercase();
        let profile_id = if lower.contains("sdez") {
            "sdez".to_string()
        } else if lower.contains("sdgb") {
            "sdgb".to_string()
        } else {
            pkg_dir
                .parent()
                .and_then(|parent| parent.file_name())
                .or_else(|| pkg_dir.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("custom")
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c.to_ascii_lowercase() } else { '_' })
                .collect()
        };

        Self::ensure_config_exists()?;
        let cfg_p = config_path();
        let raw = fs::read_to_string(&cfg_p)
            .map_err(|e| format!("读取 {} 失败: {e}", cfg_p.display()))?;
        let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
        let sec_header = format!("[profiles.{profile_id}]");
        let mut out_lines = Vec::new();
        let mut in_target = false;
        let mut found_sec = false;
        let mut replaced_path = false;

        for line in raw.lines() {
            let t = line.trim();
            if t.starts_with('[') && t.ends_with(']') {
                if in_target && !replaced_path {
                    out_lines.push(format!("path = \"{pkg_str}\""));
                    replaced_path = true;
                }
                in_target = t == sec_header;
                if in_target {
                    found_sec = true;
                }
                out_lines.push(line.to_string());
                continue;
            }
            if in_target && !t.starts_with('#') {
                if let Some((k, _)) = t.split_once('=') {
                    if k.trim() == "path" {
                        out_lines.push(format!("path = \"{pkg_str}\""));
                        replaced_path = true;
                        continue;
                    }
                }
            }
            out_lines.push(line.to_string());
        }
        if in_target && !replaced_path {
            out_lines.push(format!("path = \"{pkg_str}\""));
        } else if !found_sec {
            out_lines.push(String::new());
            out_lines.push(sec_header);
            out_lines.push(format!("path = \"{pkg_str}\""));
            out_lines.push("amdaemon_configs = \"auto\"".to_string());
            out_lines.push("sinmai_args = []".to_string());
        }

        let mut updated = out_lines.join(nl);
        updated.push_str(nl);
        fs::write(&cfg_p, updated)
            .map_err(|e| format!("写入 {} 失败: {e}", cfg_p.display()))?;
        self.list_profiles()
    }

    pub fn list_profiles(&self) -> Result<LauncherState, String> {
        let cfg = Self::load_toml()?;
        let active_proton_dir = cfg
            .get("runtime")
            .and_then(|r| r.get("proton_dir"))
            .and_then(|v| v.as_str())
            .unwrap_or("/usr/share/steam/compatibilitytools.d/proton-ge-custom")
            .to_string();
        let proton_versions = Self::discover_proton_dirs(&active_proton_dir);

        let mut profiles = Vec::new();
        if let Some(table) = cfg.get("profiles").and_then(|v| v.as_table()) {
            for (id, pval) in table {
                let path_str = pval
                    .get("path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let pkg = PathBuf::from(&path_str);
                let exists = pkg.join("Sinmai.exe").is_file() && pkg.join("amdaemon.exe").is_file();
                let writable = exists && Self::check_writable(&pkg);
                let amdaemon_configs = if exists {
                    Self::resolve_amdaemon_configs(&pkg, pval.get("amdaemon_configs"))
                } else {
                    Vec::new()
                };
                let sinmai_args = pval
                    .get("sinmai_args")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                let has_backups = Self::find_backups(&pkg).is_empty() == false;
                let (game_id, version, display_version) = if exists {
                    detect_game_id_and_version(&pkg, id)
                } else {
                    (id.to_ascii_lowercase(), String::new(), String::new())
                };

                profiles.push(GameProfileInfo {
                    id: id.clone(),
                    path: path_str,
                    exists,
                    writable,
                    game_id,
                    version,
                    display_version,
                    amdaemon_configs,
                    sinmai_args,
                    has_backups,
                });
            }
        }

        let running = self.state.lock().map(|g| g.is_some()).unwrap_or(false);
        let (active_profile, active_mode) = self
            .active_meta
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .map(|(p, m)| (Some(p), Some(m)))
            .unwrap_or((None, None));

        Ok(LauncherState {
            running,
            active_profile,
            active_mode,
            active_proton_dir,
            proton_versions,
            profiles,
        })
    }

    fn find_backups(pkg_dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let Ok(entries) = fs::read_dir(pkg_dir) else {
            return out;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if name.ends_with(BACKUP_SUFFIX) {
                    out.push(p);
                }
            }
        }
        out
    }

    fn backup_file(path: &Path) -> Result<(), String> {
        if !path.is_file() {
            return Ok(());
        }
        let bak = PathBuf::from(format!("{}{BACKUP_SUFFIX}", path.display()));
        if !bak.exists() {
            fs::copy(path, &bak).map_err(|e| format!("备份 {} 失败: {e}", path.display()))?;
        }
        Ok(())
    }

    pub fn restore_backups(pkg_dir: &Path) -> usize {
        let mut count = 0;
        for bak in Self::find_backups(pkg_dir) {
            let orig_str = bak.to_string_lossy();
            let orig = PathBuf::from(orig_str.trim_end_matches(BACKUP_SUFFIX));
            if fs::rename(&bak, &orig).is_ok() {
                count += 1;
            }
        }
        count
    }

    pub fn restore_profile(&self, profile_id: &str) -> Result<usize, String> {
        let pkg = self.resolve_profile_dir(profile_id)?;
        Ok(Self::restore_backups(&pkg))
    }

    fn resolve_profile_dir(&self, profile_id: &str) -> Result<PathBuf, String> {
        let st = self.list_profiles()?;
        let prof = st
            .profiles
            .into_iter()
            .find(|p| p.id == profile_id)
            .ok_or_else(|| format!("未找到配置 {profile_id}"))?;
        Ok(PathBuf::from(prof.path))
    }

    pub fn list_streaming_assets(&self, profile_id: &str) -> Result<Vec<StreamingAssetEntry>, String> {
        let pkg = self.resolve_profile_dir(profile_id)?;
        let sa_dir = pkg.join("Sinmai_Data/StreamingAssets");
        if !sa_dir.is_dir() {
            return Err(format!("未找到目录: {}", sa_dir.display()));
        }
        let mut out = Vec::new();
        let entries = fs::read_dir(&sa_dir).map_err(|e| e.to_string())?;
        for entry in entries.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_dir = p.is_dir();
            let mut version = String::new();
            let mut item_count = 0usize;
            if is_dir {
                if let Ok(sub) = fs::read_dir(&p) {
                    item_count = sub.count();
                }
                let dc = p.join("DataConfig.xml");
                if dc.is_file() {
                    if let Ok(xml) = fs::read_to_string(&dc) {
                        if let Some((maj, min, rel)) = parse_version_xml(&xml) {
                            let suffix = if rel >= 1 && rel <= 26 {
                                format!("-{}", (b'A' + (rel as u8 - 1)) as char)
                            } else {
                                String::new()
                            };
                            version = format!("{maj}.{min:02}{suffix}");
                        }
                    }
                }
            }
            out.push(StreamingAssetEntry {
                name,
                is_dir,
                path: p.to_string_lossy().into_owned(),
                version,
                item_count,
            });
        }
        out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
        Ok(out)
    }

    pub fn read_segatools(&self, profile_id: &str) -> Result<Vec<IniSection>, String> {
        let pkg = self.resolve_profile_dir(profile_id)?;
        let path = pkg.join("segatools.ini");
        if !path.is_file() {
            return Err(format!("未找到 {}", path.display()));
        }
        let raw = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let mut sections: Vec<IniSection> = Vec::new();
        let mut cur_sec = String::new();
        let mut pending_comment = String::new();

        for line in raw.lines() {
            let t = line.trim();
            if t.is_empty() {
                pending_comment.clear();
                continue;
            }
            if t.starts_with(';') || t.starts_with('#') {
                let c = t.trim_start_matches([';', '#', ' ']).trim();
                if !c.is_empty() {
                    if !pending_comment.is_empty() {
                        pending_comment.push_str(" / ");
                    }
                    pending_comment.push_str(c);
                }
                continue;
            }
            if t.starts_with('[') && t.ends_with(']') && t.len() >= 2 {
                cur_sec = t[1..t.len() - 1].trim().to_string();
                pending_comment.clear();
                if !sections.iter().any(|s| s.section.eq_ignore_ascii_case(&cur_sec)) {
                    sections.push(IniSection {
                        section: cur_sec.clone(),
                        entries: Vec::new(),
                    });
                }
                continue;
            }
            if let Some((k, v)) = t.split_once('=') {
                let key = k.trim().to_string();
                let value = v.trim().to_string();
                let sec_name = if cur_sec.is_empty() {
                    "global".to_string()
                } else {
                    cur_sec.clone()
                };
                if let Some(sec) = sections.iter_mut().find(|s| s.section.eq_ignore_ascii_case(&sec_name)) {
                    sec.entries.push(IniEntry {
                        key,
                        value,
                        comment: std::mem::take(&mut pending_comment),
                    });
                } else {
                    sections.push(IniSection {
                        section: sec_name,
                        entries: vec![IniEntry {
                            key,
                            value,
                            comment: std::mem::take(&mut pending_comment),
                        }],
                    });
                }
            }
        }
        sections.retain(|s| !s.entries.is_empty());
        Ok(sections)
    }

    pub fn write_segatools(&self, profile_id: &str, updates: &[IniUpdate]) -> Result<(), String> {
        let pkg = self.resolve_profile_dir(profile_id)?;
        let path = pkg.join("segatools.ini");
        if !path.is_file() {
            return Err(format!("未找到 {}", path.display()));
        }
        let pairs: Vec<(&str, &str, &str)> = updates
            .iter()
            .map(|u| (u.section.as_str(), u.key.as_str(), u.value.as_str()))
            .collect();
        Self::patch_ini_file(&path, &pairs)
    }

    fn patch_ini_file(path: &Path, updates: &[(&str, &str, &str)]) -> Result<(), String> {
        if !path.is_file() {
            return Ok(());
        }
        let raw = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
        let mut lines: Vec<String> = raw.lines().map(String::from).collect();

        for &(target_sec, key, val) in updates {
            let mut cur_sec = String::new();
            let mut sec_end = None;
            let mut replaced = false;
            let mut found_sec = false;

            for (i, line) in lines.iter_mut().enumerate() {
                let t = line.trim();
                if t.starts_with('[') && t.ends_with(']') && t.len() >= 2 {
                    if found_sec && sec_end.is_none() {
                        sec_end = Some(i);
                    }
                    cur_sec = t[1..t.len() - 1].trim().to_string();
                    if cur_sec.eq_ignore_ascii_case(target_sec) {
                        found_sec = true;
                    }
                    continue;
                }
                if cur_sec.eq_ignore_ascii_case(target_sec) && !t.starts_with(';') && !t.starts_with('#') {
                    if let Some((k, _)) = t.split_once('=') {
                        if k.trim().eq_ignore_ascii_case(key) {
                            *line = format!("{key}={val}");
                            replaced = true;
                            break;
                        }
                    }
                }
            }
            if !replaced {
                if found_sec {
                    let pos = sec_end.unwrap_or(lines.len());
                    lines.insert(pos, format!("{key}={val}"));
                } else {
                    lines.push(format!("[{target_sec}]"));
                    lines.push(format!("{key}={val}"));
                }
            }
        }
        let mut out = lines.join(nl);
        out.push_str(nl);
        fs::write(path, out).map_err(|e| e.to_string())
    }

    fn patch_aquamai_toml(path: &Path, updates: &[(&str, &str, &str)]) -> Result<(), String> {
        if !path.is_file() {
            return Ok(());
        }
        let raw = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
        let mut lines: Vec<String> = raw.lines().map(String::from).collect();

        for &(target_sec, key, toml_val) in updates {
            let mut cur_sec = String::new();
            let mut sec_end = None;
            let mut replaced = false;
            let mut found_sec = false;

            for (i, line) in lines.iter_mut().enumerate() {
                let t = line.trim();
                if t.starts_with('[') && t.ends_with(']') && t.len() >= 2 && !t.starts_with("[[") {
                    if found_sec && sec_end.is_none() {
                        sec_end = Some(i);
                    }
                    cur_sec = t[1..t.len() - 1].trim().to_string();
                    if cur_sec == target_sec {
                        found_sec = true;
                    }
                    continue;
                }
                if cur_sec == target_sec && !t.starts_with('#') {
                    if let Some((k, _)) = t.split_once('=') {
                        if k.trim() == key {
                            *line = format!("{key} = {toml_val}");
                            replaced = true;
                            break;
                        }
                    }
                }
            }
            if !replaced {
                if found_sec {
                    let pos = sec_end.unwrap_or(lines.len());
                    lines.insert(pos, format!("{key} = {toml_val}"));
                } else {
                    lines.push(format!("[{target_sec}]"));
                    lines.push(format!("{key} = {toml_val}"));
                }
            }
        }
        let mut out = lines.join(nl);
        out.push_str(nl);
        fs::write(path, out).map_err(|e| e.to_string())
    }

    fn sync_com_dosdevices(cfg: &toml::Value, pfx_dir: &Path) {
        let dosdevices = pfx_dir.join("dosdevices");
        let _ = fs::create_dir_all(&dosdevices);

        if let Some(com_ports) = cfg
            .get("hardware")
            .and_then(|h| h.get("com_ports"))
            .and_then(|c| c.as_table())
        {
            for (k, v) in com_ports {
                if let Some(target) = v.as_str() {
                    let link = dosdevices.join(k.to_ascii_lowercase());
                    let _ = fs::remove_file(&link);
                    let _ = unix_fs::symlink(target, &link);
                }
            }
        }
        for (masked, target) in [
            ("com4", "/dev/maimai_disabled_com4"),
            ("com20", "/dev/maimai_disabled_com20"),
        ] {
            let link = dosdevices.join(masked);
            let _ = fs::remove_file(&link);
            let _ = unix_fs::symlink(target, &link);
        }
    }

    fn find_runtime_shim(filename: &str) -> Option<PathBuf> {
        let direct = data_dir().join(filename);
        if direct.is_file() {
            return Some(direct);
        }
        let mut plugin_roots: Vec<PathBuf> = Vec::new();
        if let Ok(p) = std::env::var("MAI_LINUX_PLUGINS_DIR") {
            if !p.trim().is_empty() {
                plugin_roots.push(PathBuf::from(p));
            }
        }
        plugin_roots.push(data_dir().join("plugins"));
        if let Ok(exe) = std::env::current_exe() {
            let mut cur = exe.parent();
            for _ in 0..4 {
                if let Some(dir) = cur {
                    let cand = dir.join("plugins");
                    if cand.is_dir() {
                        plugin_roots.push(cand);
                        break;
                    }
                    cur = dir.parent();
                } else {
                    break;
                }
            }
        }
        for root in plugin_roots {
            if let Ok(entries) = fs::read_dir(&root) {
                for entry in entries.flatten() {
                    let pdir = entry.path();
                    if !pdir.is_dir() {
                        continue;
                    }
                    for cand in [pdir.join("shims").join(filename), pdir.join(filename)] {
                        if cand.is_file() {
                            return Some(cand);
                        }
                    }
                }
            }
        }
        None
    }

    fn ensure_proton_prefix(
        cfg: &toml::Value,
        proton_script: &Path,
        pfx_dir: &Path,
        env: &BTreeMap<String, String>,
        emit_line: &dyn Fn(&str),
    ) -> Result<(), String> {
        if pfx_dir.join("drive_c").is_dir() {
            return Ok(());
        }
        emit_line("[初始化] 首次运行，正在自动初始化 Proton Prefix（约需 10-30 秒）...");
        let status = Command::new("python3")
            .arg(proton_script)
            .args(["run", "cmd", "/c", "exit"])
            .envs(env)
            .env("SteamGameId", "0")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("执行 Proton 初始化失败: {e}"))?;
        if !status.success() && !pfx_dir.join("drive_c").is_dir() {
            return Err(format!("Proton Prefix 初始化失败 (exit={status})"));
        }
        if !pfx_dir.join("drive_c").is_dir() {
            return Err("Proton Prefix 初始化后未生成 drive_c，请检查 Proton 路径".into());
        }

        emit_line("[初始化] 正在配置串口映射与 HID 设备注册表...");
        Self::sync_com_dosdevices(cfg, pfx_dir);

        if let Some(com_ports) = cfg
            .get("hardware")
            .and_then(|h| h.get("com_ports"))
            .and_then(|c| c.as_table())
        {
            for (k, v) in com_ports {
                if let Some(target) = v.as_str() {
                    let _ = Command::new("python3")
                        .arg(proton_script)
                        .args([
                            "runinprefix",
                            "reg",
                            "add",
                            r"HKLM\Software\Wine\Ports",
                            "/v",
                            &k.to_ascii_uppercase(),
                            "/t",
                            "REG_SZ",
                            "/d",
                            target,
                            "/f",
                        ])
                        .envs(env)
                        .env("SteamGameId", "0")
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
            }
        }
        for (masked, target) in [
            ("COM4", "/dev/maimai_disabled_com4"),
            ("COM20", "/dev/maimai_disabled_com20"),
        ] {
            let _ = Command::new("python3")
                .arg(proton_script)
                .args([
                    "runinprefix",
                    "reg",
                    "add",
                    r"HKLM\Software\Wine\Ports",
                    "/v",
                    masked,
                    "/t",
                    "REG_SZ",
                    "/d",
                    target,
                    "/f",
                ])
                .envs(env)
                .env("SteamGameId", "0")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let _ = Command::new("python3")
            .arg(proton_script)
            .args([
                "runinprefix",
                "reg",
                "add",
                r"HKLM\System\CurrentControlSet\Services\winebus",
                "/v",
                "DisableHidraw",
                "/t",
                "REG_DWORD",
                "/d",
                "0",
                "/f",
            ])
            .envs(env)
            .env("SteamGameId", "0")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();

        emit_line("[初始化] Proton Prefix 初始化完成，继续启动游戏...");
        Ok(())
    }

    fn build_proton_env(cfg: &toml::Value, proton_log: bool) -> BTreeMap<String, String> {
        let rt = cfg.get("runtime");
        let steam_fallback = default_steam_dir().to_string_lossy().into_owned();
        let steam_dir = rt
            .and_then(|r| r.get("steam_dir"))
            .and_then(|v| v.as_str())
            .unwrap_or(&steam_fallback);
        let compat_fallback = default_compat_dir().to_string_lossy().into_owned();
        let compat_dir = rt
            .and_then(|r| r.get("compat_data_dir"))
            .and_then(|v| v.as_str())
            .unwrap_or(&compat_fallback);
        let overrides = rt
            .and_then(|r| r.get("winedlloverrides"))
            .and_then(|v| v.as_str())
            .unwrap_or("version=n,b");
        let ia32cap = rt
            .and_then(|r| r.get("openssl_ia32cap"))
            .and_then(|v| v.as_str())
            .unwrap_or("~0x200000200000000");
        let pipewire = rt
            .and_then(|r| r.get("pipewire_latency"))
            .and_then(|v| v.as_str())
            .unwrap_or("128/48000");

        let mut env: BTreeMap<String, String> = std::env::vars().collect();
        env.insert("STEAM_COMPAT_CLIENT_INSTALL_PATH".into(), steam_dir.into());
        env.insert("STEAM_COMPAT_DATA_PATH".into(), compat_dir.into());
        env.insert("WINEDLLOVERRIDES".into(), overrides.into());
        env.insert("OPENSSL_ia32cap".into(), ia32cap.into());
        env.insert("PIPEWIRE_LATENCY".into(), pipewire.into());
        if proton_log {
            env.insert("PROTON_LOG".into(), "1".into());
            env.insert(
                "PROTON_LOG_DIR".into(),
                data_dir().join("logs").to_string_lossy().into_owned(),
            );
        }
        if let Some(extra) = rt.and_then(|r| r.get("extra_env")).and_then(|v| v.as_table()) {
            for (k, v) in extra {
                if let Some(s) = v.as_str() {
                    env.insert(k.clone(), s.to_string());
                }
            }
        }
        env
    }

    pub fn launch(
        &self,
        req: LaunchRequest,
        noron: &NoronSession,
        _keepalive: &KeepaliveManager,
        emit: EventCallback,
    ) -> Result<(), String> {
        {
            let guard = self.state.lock().map_err(|e| e.to_string())?;
            if guard.is_some() {
                return Err("游戏已经在运行中".into());
            }
        }

        // Release Noron exclusive USB handle before launching the game.
        if noron.is_connected() {
            noron.disconnect();
            emit(
                "launcher_log",
                serde_json::json!({ "line": "[准备] 已自动断开 Noron USB 占用，交还手台给游戏" }),
            );
            thread::sleep(Duration::from_millis(200));
        }

        let cfg = Self::load_toml()?;
        let rt = cfg.get("runtime");
        let proton_dir = rt
            .and_then(|r| r.get("proton_dir"))
            .and_then(|v| v.as_str())
            .unwrap_or("/usr/share/steam/compatibilitytools.d/proton-ge-custom");
        let proton_script = PathBuf::from(proton_dir).join("proton");
        if !proton_script.is_file() {
            return Err(format!("找不到 Proton 脚本: {}", proton_script.display()));
        }

        let compat_dir = rt
            .and_then(|r| r.get("compat_data_dir"))
            .and_then(|v| v.as_str())
            .map(PathBuf::from)
            .unwrap_or_else(default_compat_dir);
        let _ = fs::create_dir_all(&compat_dir);
        let pfx_dir = compat_dir.join("pfx");

        let prof_table = cfg
            .get("profiles")
            .and_then(|v| v.as_table())
            .and_then(|t| t.get(&req.profile))
            .ok_or_else(|| format!("未在 config.toml 中找到 profile '{}'", req.profile))?;
        let pkg_str = prof_table
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "profile 缺少 path".to_string())?;
        let pkg_dir = PathBuf::from(pkg_str);
        if !pkg_dir.join("Sinmai.exe").is_file() || !pkg_dir.join("amdaemon.exe").is_file() {
            return Err(format!("无效的游戏目录: {}", pkg_dir.display()));
        }
        if !Self::check_writable(&pkg_dir) {
            return Err(format!("游戏目录不可写: {}", pkg_dir.display()));
        }

        let am_configs =
            Self::resolve_amdaemon_configs(&pkg_dir, prof_table.get("amdaemon_configs"));
        if am_configs.is_empty() {
            return Err("未找到任何 amdaemon config_*.json".into());
        }

        let mut sinmai_args: Vec<String> = prof_table
            .get("sinmai_args")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(m) = req.monitor {
            sinmai_args.push("-monitor".into());
            sinmai_args.push(m.to_string());
        }
        for tok in req.extra_args.split_whitespace() {
            sinmai_args.push(tok.to_string());
        }

        let mut env = Self::build_proton_env(&cfg, req.proton_log);
        if req.wayland {
            env.insert("PROTON_ENABLE_WAYLAND".into(), "1".into());
        }

        if pfx_dir.join("drive_c").is_dir() {
            Self::sync_com_dosdevices(&cfg, &pfx_dir);
        }

        // Apply temporary config patches.
        let is_cab = req.mode == "cab";
        let mut need_restore = false;
        if is_cab {
            Self::restore_backups(&pkg_dir);
            if let Some(com3) = cfg
                .get("hardware")
                .and_then(|h| h.get("com_ports"))
                .and_then(|c| c.get("com3"))
                .and_then(|v| v.as_str())
            {
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                while std::time::Instant::now() < deadline && !Path::new(com3).exists() {
                    thread::sleep(Duration::from_millis(100));
                }
            }
            if req.virtual_aime {
                let p = pkg_dir.join("segatools.ini");
                Self::backup_file(&p)?;
                Self::patch_ini_file(&p, &[("AIME", "Enable", "1")])?;
                need_restore = true;
            }
            if req.dummy_touch {
                let p = pkg_dir.join("mai2.ini");
                Self::backup_file(&p)?;
                Self::patch_ini_file(&p, &[("AM", "DummyTouchPanel", "1")])?;
                need_restore = true;
            }
            if req.borderless {
                let p = pkg_dir.join("AquaMai.toml");
                if p.is_file() {
                    Self::backup_file(&p)?;
                    Self::patch_aquamai_toml(
                        &p,
                        &[
                            ("GameSystem.Window", "Windowed", "true"),
                            ("GameSystem.Window", "Borderless", "true"),
                        ],
                    )?;
                    need_restore = true;
                }
            }
            let probed_devs = probe_devices();
            let is_keyboard_mode = probed_devs
                .iter()
                .any(|d| d.model.map(|m| m.mode == DeviceMode::Keyboard).unwrap_or(false));
            let is_hid_mode = probed_devs
                .iter()
                .any(|d| d.model.map(|m| m.mode == DeviceMode::Hid).unwrap_or(false));
            if is_keyboard_mode {
                let sega = pkg_dir.join("segatools.ini");
                if sega.is_file() {
                    Self::backup_file(&sega)?;
                    Self::patch_ini_file(&sega, &[("io4", "Enable", "1")])?;
                    need_restore = true;
                }
                let aq = pkg_dir.join("AquaMai.toml");
                if aq.is_file() {
                    Self::backup_file(&aq)?;
                    Self::patch_aquamai_toml(
                        &aq,
                        &[
                            ("GameSystem.KeyMap", "Disabled", "false"),
                            ("GameSystem.KeyMap", "DisableIO4_1P", "true"),
                            ("GameSystem.KeyMap", "DisableIO4_2P", "true"),
                            ("GameSystem.KeyMap", "DisableIO4System", "true"),
                            ("GameSystem.KeyMap", "DisableDebugInput", "false"),
                        ],
                    )?;
                    need_restore = true;
                }
                emit("launcher_log", serde_json::json!({
                    "line": "[配置] 检测到 ADX3 处于 Keyboard 模式，已启用虚拟 IO4 占位并启用 AquaMai 键盘映射"
                }));
            } else if is_hid_mode {
                let sega = pkg_dir.join("segatools.ini");
                if sega.is_file() {
                    Self::backup_file(&sega)?;
                    Self::patch_ini_file(&sega, &[("io4", "Enable", "1")])?;
                    need_restore = true;
                }
                let aq = pkg_dir.join("AquaMai.toml");
                if aq.is_file() {
                    Self::backup_file(&aq)?;
                    Self::patch_aquamai_toml(
                        &aq,
                        &[
                            ("GameSystem.AdxHidInput", "Disabled", "false"),
                            ("GameSystem.AdxHidInput", "HotPlugSupport", "true"),
                        ],
                    )?;
                    need_restore = true;
                }
                emit("launcher_log", serde_json::json!({
                    "line": "[配置] 检测到 ADX3 处于 HID 模式，已启用虚拟 IO4 占位与 AquaMai [GameSystem.AdxHidInput]"
                }));
            }
        } else {
            let mai2 = pkg_dir.join("mai2.ini");
            Self::backup_file(&mai2)?;
            Self::patch_ini_file(&mai2, &[("AM", "DummyTouchPanel", "1")])?;
            let sega = pkg_dir.join("segatools.ini");
            Self::backup_file(&sega)?;
            Self::patch_ini_file(&sega, &[("io4", "Enable", "1"), ("aime", "Enable", "1")])?;
            if !req.no_aquamai_patch {
                let aq = pkg_dir.join("AquaMai.toml");
                if aq.is_file() {
                    Self::backup_file(&aq)?;
                    Self::patch_aquamai_toml(
                        &aq,
                        &[
                            ("GameSystem.Window", "Windowed", "true"),
                            ("GameSystem.Window", "Width", "720"),
                            ("GameSystem.Window", "Height", "1280"),
                            ("GameSystem.ExteraMouseInput", "Disabled", "false"),
                            ("GameSystem.KeyMap", "Disabled", "false"),
                        ],
                    )?;
                }
            }
            need_restore = true;
        }

        let startup_delay = rt
            .and_then(|r| r.get("amdaemon_startup_delay"))
            .and_then(|v| v.as_float())
            .unwrap_or(2.0);

        let logs_dir = data_dir().join("logs");
        let _ = fs::create_dir_all(&logs_dir);
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let am_log_path = logs_dir.join(format!("gui_{ts}_{}_amdaemon.log", req.profile));
        let sinmai_log_path = logs_dir.join(format!("gui_{ts}_{}_sinmai.log", req.profile));

        let stop_requested = Arc::new(AtomicBool::new(false));
        {
            let mut g = self.state.lock().map_err(|e| e.to_string())?;
            *g = Some(RunningGame {
                profile_dir: pkg_dir.clone(),
                am_pid: None,
                sinmai_pid: None,
                stop_requested: Arc::clone(&stop_requested),
            });
        }
        if let Ok(mut meta) = self.active_meta.lock() {
            *meta = Some((req.profile.clone(), req.mode.clone()));
        }

        let state_arc = Arc::clone(&self.state);
        let meta_arc = Arc::clone(&self.active_meta);
        let emit_c = Arc::clone(&emit);
        let cfg_for_thread = cfg.clone();

        thread::spawn(move || {
            let mut am_child: Option<Child> = None;
            let mut sinmai_child: Option<Child> = None;

            let emit_line = |msg: &str| {
                emit_c("launcher_log", serde_json::json!({ "line": msg }));
            };

            emit_line(&format!(
                "[启动] {} ({} 模式) -> {}",
                req.profile,
                req.mode,
                pkg_dir.display()
            ));

            let init_ok = match Self::ensure_proton_prefix(
                &cfg_for_thread,
                &proton_script,
                &pfx_dir,
                &env,
                &emit_line,
            ) {
                Ok(()) => {
                    Self::sync_com_dosdevices(&cfg_for_thread, &pfx_dir);
                    true
                }
                Err(e) => {
                    emit_line(&format!("[错误] {e}"));
                    false
                }
            };

            let tail_stop = Arc::new(AtomicBool::new(false));
            let tail_handle = if init_ok && !stop_requested.load(Ordering::SeqCst) {
                let tail_flag = Arc::clone(&tail_stop);
                let tail_am = am_log_path.clone();
                let tail_sin = sinmai_log_path.clone();
                let tail_emit = Arc::clone(&emit_c);
                Some(thread::spawn(move || {
                    let mut pos_am: u64 = 0;
                    let mut pos_sin: u64 = 0;
                    let poll_file = |path: &Path, pos: &mut u64, tag: &str| {
                        if let Ok(mut f) = fs::File::open(path) {
                            if f.seek(SeekFrom::Start(*pos)).is_ok() {
                                let mut chunk = String::new();
                                if let Ok(n) = f.read_to_string(&mut chunk) {
                                    if n > 0 {
                                        *pos += n as u64;
                                        let lines: Vec<&str> = chunk.lines().collect();
                                        let start = lines.len().saturating_sub(40);
                                        let batched = lines[start..]
                                            .iter()
                                            .map(|l| format!("[{tag}] {l}"))
                                            .collect::<Vec<_>>()
                                            .join("\n");
                                        if !batched.is_empty() {
                                            tail_emit(
                                                "launcher_log",
                                                serde_json::json!({ "line": batched }),
                                            );
                                        }
                                    }
                                }
                            }
                        }
                    };
                    while !tail_flag.load(Ordering::SeqCst) {
                        poll_file(&tail_am, &mut pos_am, "amdaemon");
                        poll_file(&tail_sin, &mut pos_sin, "Sinmai");
                        thread::sleep(Duration::from_millis(250));
                    }
                    poll_file(&tail_am, &mut pos_am, "amdaemon");
                    poll_file(&tail_sin, &mut pos_sin, "Sinmai");
                }))
            } else {
                None
            };

            if init_ok && !stop_requested.load(Ordering::SeqCst) {
                let mut am_cmd = Command::new("python3");
                am_cmd
                    .arg(&proton_script)
                    .args(["runinprefix", "inject.exe", "-d", "-k", "mai2hook.dll", "amdaemon.exe", "-f", "-c"])
                    .args(&am_configs)
                    .current_dir(&pkg_dir)
                    .envs(&env)
                    .env("SteamGameId", "amdaemon");

                if let Ok(f) = fs::File::create(&am_log_path) {
                    if let Ok(f2) = f.try_clone() {
                        am_cmd.stdout(Stdio::from(f)).stderr(Stdio::from(f2));
                    }
                }

                match am_cmd.spawn() {
                    Ok(ch) => {
                        let pid = ch.id();
                        if let Ok(mut g) = state_arc.lock() {
                            if let Some(ref mut rg) = *g {
                                rg.am_pid = Some(pid);
                            }
                        }
                        am_child = Some(ch);
                    }
                    Err(e) => {
                        emit_line(&format!("[错误] 启动 amdaemon 失败: {e}"));
                    }
                }

                thread::sleep(Duration::from_secs_f64(startup_delay));
            }

            if init_ok && !stop_requested.load(Ordering::SeqCst) {
                let com_fix = Self::find_runtime_shim("com_timeout_fix.dll");
                let mut sinmai_cmd = Command::new("python3");
                sinmai_cmd.arg(&proton_script).arg("runinprefix");

                if is_cab && pkg_dir.join("inject.exe").is_file() {
                    if let Some(ref dll_path) = com_fix {
                        let win_dll = format!("Z:{}", dll_path.to_string_lossy().replace('/', "\\"));
                        sinmai_cmd.args(["inject.exe", "-d", "-k", &win_dll, "Sinmai.exe"]);
                    } else {
                        sinmai_cmd.arg("Sinmai.exe");
                    }
                } else {
                    sinmai_cmd.arg("Sinmai.exe");
                }
                sinmai_cmd.args(&sinmai_args);
                sinmai_cmd
                    .current_dir(&pkg_dir)
                    .envs(&env)
                    .env("SteamGameId", "sinmai");

                if let Ok(f) = fs::File::create(&sinmai_log_path) {
                    if let Ok(f2) = f.try_clone() {
                        sinmai_cmd.stdout(Stdio::from(f)).stderr(Stdio::from(f2));
                    }
                }

                if is_cab {
                    if let Some(shim) = Self::find_runtime_shim("libserial_tiocm_shim.so") {
                        let prev = env.get("LD_PRELOAD").cloned().unwrap_or_default();
                        let next = if prev.is_empty() {
                            shim.to_string_lossy().into_owned()
                        } else {
                            format!("{}:{prev}", shim.display())
                        };
                        sinmai_cmd.env("LD_PRELOAD", next);
                    }
                }

                match sinmai_cmd.spawn() {
                    Ok(ch) => {
                        let pid = ch.id();
                        if let Ok(mut g) = state_arc.lock() {
                            if let Some(ref mut rg) = *g {
                                rg.sinmai_pid = Some(pid);
                            }
                        }
                        sinmai_child = Some(ch);
                    }
                    Err(e) => {
                        emit_line(&format!("[错误] 启动 Sinmai.exe 失败: {e}"));
                    }
                }
            }

            if let Some(ref mut ch) = sinmai_child {
                let mut seen_sinmai = false;
                let mut missing_ticks = 0u32;
                let started_at = std::time::Instant::now();
                loop {
                    match ch.try_wait() {
                        Ok(Some(st)) => {
                            emit_line(&format!("[退出] Sinmai.exe 已退出 ({st})"));
                            break;
                        }
                        Ok(None) => {}
                        Err(e) => {
                            emit_line(&format!("[退出] 等待 Sinmai.exe 失败: {e}"));
                            break;
                        }
                    }
                    if stop_requested.load(Ordering::SeqCst) {
                        emit_line("[退出] 收到停止请求，正在清理游戏进程...");
                        break;
                    }
                    if has_sinmai_process() {
                        seen_sinmai = true;
                        missing_ticks = 0;
                    } else if seen_sinmai || started_at.elapsed() >= Duration::from_secs(10) {
                        missing_ticks += 1;
                        if missing_ticks >= 3 {
                            emit_line("[退出] 检测到 Sinmai.exe 窗口已关闭，正在清理后台进程...");
                            break;
                        }
                    }
                    thread::sleep(Duration::from_millis(250));
                }
            }

            tail_stop.store(true, Ordering::SeqCst);
            if let Some(h) = tail_handle {
                let _ = h.join();
            }

            // Kill wineserver first so Proton wrappers & amdaemon release handles immediately.
            if let Some(ws) = proton_script
                .parent()
                .map(|p| p.join("files/bin/wineserver"))
                .filter(|p| p.is_file())
            {
                let _ = Command::new(ws)
                    .arg("-k")
                    .env("WINEPREFIX", &pfx_dir)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            if let Some(ref mut ch) = sinmai_child {
                let _ = ch.kill();
                let _ = ch.wait();
            }
            if let Some(ref mut am) = am_child {
                let _ = am.kill();
                let _ = am.wait();
            }

            if need_restore {
                let restored = Self::restore_backups(&pkg_dir);
                if restored > 0 {
                    emit_line(&format!("[还原] 已自动还原 {restored} 个临时配置文件"));
                }
            }

            if let Ok(mut g) = state_arc.lock() {
                *g = None;
            }
            if let Ok(mut m) = meta_arc.lock() {
                *m = None;
            }
            emit_c("launcher_stopped", serde_json::json!({}));
        });

        Ok(())
    }

    pub fn kill_game(&self) -> Result<(), String> {
        let cfg = Self::load_toml()?;
        let rt = cfg.get("runtime");
        let proton_dir = rt
            .and_then(|r| r.get("proton_dir"))
            .and_then(|v| v.as_str())
            .unwrap_or("/usr/share/steam/compatibilitytools.d/proton-ge-custom");
        let compat_dir = rt
            .and_then(|r| r.get("compat_data_dir"))
            .and_then(|v| v.as_str())
            .map(PathBuf::from)
            .unwrap_or_else(default_compat_dir);
        let _ = fs::create_dir_all(&compat_dir);
        let pfx_dir = compat_dir.join("pfx");

        if let Ok(g) = self.state.lock() {
            if let Some(ref rg) = *g {
                rg.stop_requested.store(true, Ordering::SeqCst);
                if let Some(pid) = rg.sinmai_pid {
                    let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).status();
                }
                if let Some(pid) = rg.am_pid {
                    let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).status();
                }
            }
        }

        let ws = PathBuf::from(proton_dir).join("files/bin/wineserver");
        if ws.is_file() {
            let _ = Command::new(ws)
                .arg("-k")
                .env("WINEPREFIX", &pfx_dir)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        Ok(())
    }
}

impl Drop for GameLauncher {
    fn drop(&mut self) {
        let pkg_dir = self
            .state
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|r| r.profile_dir.clone()));
        if pkg_dir.is_some() {
            let _ = self.kill_game();
            if let Some(dir) = pkg_dir {
                Self::restore_backups(&dir);
            }
        }
    }
}
